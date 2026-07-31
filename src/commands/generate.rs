use crate::commands::cli::Cli;
use crate::commands::interactive::{self, InteractiveSelector};
use crate::commands::prompt_budget::{build_budgeted_prompt, BudgetedPrompt};
use crate::{gateway::LLMGateway, providers::ProviderType, types::ChatMessage};
use anyhow::{Context, Result};
use std::process::Command;
use std::str::FromStr;

/// Generate a commit message using AI (non-interactive mode)
pub async fn generate_commit(cli: &Cli) -> Result<()> {
    let max_input_bytes = cli.get_max_input_bytes()?;

    // Get git diff
    let diff = get_git_diff()?;
    if diff.trim().is_empty() {
        println!("No changes detected. Please stage some changes first.");
        return Ok(());
    }

    // Initialize the LLM gateway
    let gateway = LLMGateway::from_env()
        .await
        .context("Failed to initialize LLM gateway. Please check your environment variables.")?;

    // Determine which provider to use and model
    let (provider_type, model_override) = parse_provider_and_model(&cli.model, &gateway)?;

    // Check if the specified provider is available
    if !gateway.has_provider(&provider_type) {
        return Err(anyhow::anyhow!(
            "Provider {:?} is not configured. Available providers: {:?}",
            provider_type,
            gateway.available_providers()
        ));
    }

    // Create the prompt for commit message generation
    let system_prompt = create_system_prompt(cli.get_rules().as_deref());
    let budgeted_prompt = build_budgeted_prompt(
        system_prompt,
        cli.context.as_deref(),
        &diff,
        max_input_bytes,
    )?;
    warn_if_truncated(&budgeted_prompt);

    let messages = vec![
        ChatMessage::system(budgeted_prompt.system),
        ChatMessage::user(budgeted_prompt.user),
    ];

    println!("Generating commit message using {:?}...", provider_type);

    // Single candidate generation
    let response = gateway
        .chat_with_options(
            messages,
            Some(provider_type),
            model_override,
            Some(cli.max_tokens),
            Some(cli.temperature),
        )
        .await
        .context("Failed to generate commit message")?;

    let commit_message = response
        .content()
        .ok_or_else(|| anyhow::anyhow!("No content in response"))?
        .trim()
        .to_string();

    // Output or commit
    if cli.dry_run {
        println!("Generated commit message (dry run):");
        println!("---");
        println!("{}", commit_message);
        println!("---");
    } else {
        // Create the actual commit
        create_commit(&commit_message)?;
        println!("Commit created successfully:");
        println!("{}", commit_message);
    }

    Ok(())
}

/// Generate a commit message using AI (interactive mode)
pub async fn generate_commit_interactive(cli: &Cli, candidate_count: u8) -> Result<()> {
    // Decide the fallback before collecting the diff or constructing a prompt.
    if !interactive::is_interactive_available() {
        interactive::warn_non_interactive();
        println!("Falling back to non-interactive mode...");
        return generate_commit(cli).await;
    }

    let max_input_bytes = cli.get_max_input_bytes()?;

    // Get git diff
    let diff = get_git_diff()?;
    if diff.trim().is_empty() {
        println!("No changes detected. Please stage some changes first.");
        return Ok(());
    }

    // Initialize the LLM gateway
    let gateway = LLMGateway::from_env()
        .await
        .context("Failed to initialize LLM gateway. Please check your environment variables.")?;

    // Determine which provider to use and model
    let (provider_type, model_override) = parse_provider_and_model(&cli.model, &gateway)?;

    // Check if the specified provider is available
    if !gateway.has_provider(&provider_type) {
        return Err(anyhow::anyhow!(
            "Provider {:?} is not configured. Available providers: {:?}",
            provider_type,
            gateway.available_providers()
        ));
    }

    // Create the prompt for commit message generation
    let system_prompt = create_system_prompt(cli.get_rules().as_deref());
    let budgeted_prompt = build_budgeted_prompt(
        system_prompt,
        cli.context.as_deref(),
        &diff,
        max_input_bytes,
    )?;
    warn_if_truncated(&budgeted_prompt);

    let messages = vec![
        ChatMessage::system(budgeted_prompt.system),
        ChatMessage::user(budgeted_prompt.user),
    ];

    // Generate multiple candidates in parallel
    let candidates = generate_multiple_candidates(
        &gateway,
        messages.clone(),
        provider_type,
        model_override.clone(),
        cli.max_tokens,
        cli.temperature,
        candidate_count,
    )
    .await?;

    // Deduplicate candidates
    let unique_candidates = InteractiveSelector::deduplicate(candidates);

    if unique_candidates.is_empty() {
        return Err(anyhow::anyhow!("Failed to generate any commit messages"));
    }

    // Handle interactive flow with candidate selection and regeneration
    let final_message = handle_interactive_flow(
        unique_candidates,
        &gateway,
        messages,
        provider_type,
        model_override,
        cli.max_tokens,
        cli.temperature,
        candidate_count,
    )
    .await?;

    // Output or commit
    if cli.dry_run {
        println!("Generated commit message (dry run):");
        println!("---");
        println!("{}", final_message);
        println!("---");
    } else {
        // Create the actual commit
        create_commit(&final_message)?;
        println!("Commit created successfully:");
        println!("{}", final_message);
    }

    Ok(())
}

/// Parse provider and model from CLI option
fn parse_provider_and_model(
    model_option: &Option<String>,
    gateway: &LLMGateway,
) -> Result<(ProviderType, Option<String>)> {
    if let Some(provider_str) = model_option {
        // Check if it's in provider/model format
        let parts: Vec<&str> = provider_str.split('/').collect();
        if parts.len() == 2 {
            let provider = ProviderType::from_str(parts[0])
                .map_err(|_| anyhow::anyhow!("Invalid provider: {}", parts[0]))?;
            let model = parts[1].to_string();
            Ok((provider, Some(model)))
        } else {
            let provider = ProviderType::from_str(provider_str)
                .map_err(|_| anyhow::anyhow!("Invalid provider: {}", provider_str))?;
            Ok((provider, None))
        }
    } else {
        Ok((gateway.default_provider(), None))
    }
}

/// Generate multiple candidates in parallel
async fn generate_multiple_candidates(
    gateway: &LLMGateway,
    messages: Vec<ChatMessage>,
    provider_type: ProviderType,
    model_override: Option<String>,
    max_tokens: u32,
    temperature: f32,
    count: u8,
) -> Result<Vec<String>> {
    println!(
        "Generating {} candidates using {:?}...",
        count, provider_type
    );

    let mut handles = Vec::new();

    for _ in 0..count {
        let gateway_clone = gateway.clone();
        let messages_clone = messages.clone();
        let model_clone = model_override.clone();

        let handle = tokio::spawn(async move {
            gateway_clone
                .chat_with_options(
                    messages_clone,
                    Some(provider_type),
                    model_clone,
                    Some(max_tokens),
                    Some(temperature),
                )
                .await
        });

        handles.push(handle);
    }

    // Wait for all candidates to complete
    let results = futures::future::join_all(handles).await;

    // Collect successful results
    let mut candidates = Vec::new();
    for result in results {
        match result {
            Ok(Ok(response)) => {
                if let Some(content) = response.content() {
                    candidates.push(content.trim().to_string());
                }
            }
            Ok(Err(e)) => {
                eprintln!("Warning: Failed to generate one candidate: {}", e);
            }
            Err(e) => {
                eprintln!("Warning: Task failed: {}", e);
            }
        }
    }

    if candidates.is_empty() {
        return Err(anyhow::anyhow!("Failed to generate any candidates"));
    }

    Ok(candidates)
}

/// Handle interactive flow with candidate selection and regeneration
#[allow(clippy::too_many_arguments)]
async fn handle_interactive_flow(
    initial_candidates: Vec<String>,
    gateway: &LLMGateway,
    messages: Vec<ChatMessage>,
    provider_type: ProviderType,
    model_override: Option<String>,
    max_tokens: u32,
    temperature: f32,
    candidate_count: u8,
) -> Result<String> {
    let mut candidates = initial_candidates;

    loop {
        let selector = InteractiveSelector::new(candidates.clone());

        // Let user select a candidate
        match selector.select_candidate()? {
            Some(selected) => {
                // Directly use the selected message
                return Ok(selected);
            }
            None => {
                // User requested regeneration
                println!("Regenerating candidates...");

                let new_candidates = if candidate_count > 1 {
                    generate_multiple_candidates(
                        gateway,
                        messages.clone(),
                        provider_type,
                        model_override.clone(),
                        max_tokens,
                        temperature,
                        candidate_count,
                    )
                    .await?
                } else {
                    let response = gateway
                        .chat_with_options(
                            messages.clone(),
                            Some(provider_type),
                            model_override.clone(),
                            Some(max_tokens),
                            Some(temperature),
                        )
                        .await
                        .context("Failed to generate commit message")?;

                    let commit_message = response
                        .content()
                        .ok_or_else(|| anyhow::anyhow!("No content in response"))?
                        .trim()
                        .to_string();

                    vec![commit_message]
                };

                // Deduplicate new candidates
                let unique_candidates = InteractiveSelector::deduplicate(new_candidates);

                if unique_candidates.is_empty() {
                    return Err(anyhow::anyhow!("Failed to generate any commit messages"));
                }

                // Update candidates for next iteration
                candidates = unique_candidates;
            }
        }
    }
}

/// Get the git diff for staged changes
fn get_git_diff() -> Result<String> {
    let output = Command::new("git")
        .args(["diff", "--cached"])
        .output()
        .context("Failed to execute git diff command")?;

    if !output.status.success() {
        return Err(anyhow::anyhow!(
            "Git diff failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    let diff = String::from_utf8(output.stdout).context("Git diff output is not valid UTF-8")?;

    // If no staged changes, try to get unstaged changes
    if diff.trim().is_empty() {
        let output = Command::new("git")
            .args(["diff"])
            .output()
            .context("Failed to execute git diff command for unstaged changes")?;

        if output.status.success() {
            let unstaged_diff =
                String::from_utf8(output.stdout).context("Git diff output is not valid UTF-8")?;

            if !unstaged_diff.trim().is_empty() {
                println!("No staged changes found. Showing unstaged changes:");
                println!("Tip: Use 'git add' to stage changes before generating commit message.");
                return Ok(unstaged_diff);
            }
        }
    }

    Ok(diff)
}

/// Create the system prompt for commit message generation
fn create_system_prompt(additional_rules: Option<&str>) -> String {
    let mut prompt = r#"You are an expert at writing clear, concise git commit messages following conventional commit format.

Rules for commit messages:
1. Use conventional commit format: type(scope): description
2. Types: feat, fix, docs, style, refactor, test, chore, perf, ci, build
3. Keep the first line under 50 characters
4. Use imperative mood (e.g., "add" not "added" or "adds")
5. Don't end the subject line with a period
6. If needed, add a blank line and more detailed explanation
7. Don't output in markdown format

Examples:
- feat: add user authentication system
- fix: resolve memory leak in data processing
- docs: update API documentation for v2.0
- refactor: simplify error handling logic"#.to_string();

    if let Some(rules) = additional_rules {
        prompt.push_str(&format!("\n\nAdditional rules:\n{}", rules));
    }

    prompt.push_str("\n\nGenerate a commit message based on the provided git diff.");
    prompt
}

fn warn_if_truncated(prompt: &BudgetedPrompt) {
    if let Some(warning) = format_truncation_warning(prompt) {
        eprintln!("{}", warning);
    }
}

fn format_truncation_warning(prompt: &BudgetedPrompt) -> Option<String> {
    if !prompt.context_truncated && !prompt.diff_truncated {
        return None;
    }

    Some(format!(
        "Warning: prompt truncated (original_bytes={}, final_bytes={}, context_truncated={}, diff_truncated={})",
        prompt.original_bytes,
        prompt.final_bytes,
        if prompt.context_truncated { "yes" } else { "no" },
        if prompt.diff_truncated { "yes" } else { "no" },
    ))
}

/// Create a git commit with the generated message
fn create_commit(message: &str) -> Result<()> {
    let output = Command::new("git")
        .args(["commit", "-m", message])
        .output()
        .context("Failed to execute git commit command")?;

    if !output.status.success() {
        return Err(anyhow::anyhow!(
            "Git commit failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::format_truncation_warning;
    use crate::commands::prompt_budget::BudgetedPrompt;

    #[test]
    fn fitting_prompt_has_no_warning() {
        let prompt = BudgetedPrompt {
            system: "system".to_string(),
            user: "user".to_string(),
            original_bytes: 10,
            final_bytes: 10,
            context_truncated: false,
            diff_truncated: false,
        };

        assert_eq!(format_truncation_warning(&prompt), None);
    }

    #[test]
    fn truncation_warning_contains_only_minimum_fields() {
        let prompt = BudgetedPrompt {
            system: "secret rules".to_string(),
            user: "secret diff path".to_string(),
            original_bytes: 100,
            final_bytes: 80,
            context_truncated: true,
            diff_truncated: false,
        };

        let warning = format_truncation_warning(&prompt).unwrap();
        assert_eq!(
            warning,
            "Warning: prompt truncated (original_bytes=100, final_bytes=80, context_truncated=yes, diff_truncated=no)"
        );
        assert!(!warning.contains("secret"));
    }
}
