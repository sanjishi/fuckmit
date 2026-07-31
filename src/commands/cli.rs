use clap::{Parser, Subcommand};
use std::env;

pub const DEFAULT_MAX_INPUT_BYTES: usize = 24_576;
pub const MIN_MAX_INPUT_BYTES: usize = 8_192;

#[derive(Parser)]
#[command(name = "fuckmit")]
#[command(about = "AI-powered git commit message generator")]
#[command(version)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Commands>,

    /// Show the generated message without committing
    #[arg(short, long)]
    pub dry_run: bool,

    /// Specify which AI model to use (openai, azure, deepseek, qwen) or provider/model format (e.g., openai/gpt-4)
    #[arg(short, long)]
    pub model: Option<String>,

    /// Additional rules for commit message generation
    #[arg(short, long)]
    pub rules: Option<String>,

    /// Additional context for the changes
    #[arg(short, long)]
    pub context: Option<String>,

    /// Maximum number of tokens for the generated message
    #[arg(long, default_value = "8192")]
    pub max_tokens: u32,

    /// Maximum UTF-8 bytes in provider message content (default: 24576, minimum: 8192)
    #[arg(long, value_name = "BYTES")]
    pub max_input_bytes: Option<String>,

    /// Temperature for AI generation (0.0 to 2.0)
    #[arg(long, default_value = "0.7")]
    pub temperature: f32,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Generate commit message interactively with multiple candidates
    #[command(alias = "i")]
    Interactive {
        /// Number of commit message candidates to generate (1-5)
        #[arg(short, long, value_parser = clap::value_parser!(u8).range(1..=5), default_value = "3")]
        candidates: u8,
    },
}

impl Cli {
    /// Get the rules to use, with CLI flag taking precedence over environment variable
    pub fn get_rules(&self) -> Option<String> {
        // CLI flag takes precedence
        if let Some(ref rules) = self.rules {
            return Some(rules.clone());
        }

        // Fall back to environment variable
        if let Ok(env_rules) = env::var("FUCKMIT_RULES") {
            // Treat empty string as None
            if !env_rules.trim().is_empty() {
                return Some(env_rules);
            }
        }

        None
    }

    /// Resolve the input budget without reading the environment when the CLI value exists.
    pub fn get_max_input_bytes(&self) -> anyhow::Result<usize> {
        if let Some(cli_value) = self.max_input_bytes.as_deref() {
            return resolve_max_input_bytes(Some(cli_value), None);
        }

        let env_value = match env::var("FUCKMIT_MAX_INPUT_BYTES") {
            Ok(value) => Some(value),
            Err(env::VarError::NotPresent) => None,
            Err(env::VarError::NotUnicode(_)) => {
                return Err(anyhow::anyhow!(
                    "FUCKMIT_MAX_INPUT_BYTES is not valid UTF-8"
                ));
            }
        };

        resolve_max_input_bytes(None, env_value.as_deref())
    }

    pub async fn execute(&self) -> anyhow::Result<()> {
        // Handle subcommands
        if let Some(command) = &self.command {
            match command {
                Commands::Interactive { candidates } => {
                    use super::generate;
                    return generate::generate_commit_interactive(self, *candidates).await;
                }
            }
        }

        // Default: execute the generate command (non-interactive)
        use super::generate;
        generate::generate_commit(self).await
    }
}

pub fn resolve_max_input_bytes(
    cli_value: Option<&str>,
    env_value: Option<&str>,
) -> anyhow::Result<usize> {
    let value = cli_value.or(env_value);
    let max_input_bytes = match value {
        Some(value) => value
            .parse::<usize>()
            .map_err(|_| anyhow::anyhow!("Invalid max input bytes: {}", value))?,
        None => DEFAULT_MAX_INPUT_BYTES,
    };

    if max_input_bytes < MIN_MAX_INPUT_BYTES {
        return Err(anyhow::anyhow!(
            "Maximum input bytes must be at least {}",
            MIN_MAX_INPUT_BYTES
        ));
    }

    Ok(max_input_bytes)
}

#[cfg(test)]
mod tests {
    use super::{resolve_max_input_bytes, DEFAULT_MAX_INPUT_BYTES, MIN_MAX_INPUT_BYTES};

    #[test]
    fn cli_value_takes_precedence_without_parsing_environment() {
        assert_eq!(
            resolve_max_input_bytes(Some("16384"), Some("invalid")).unwrap(),
            16384
        );
    }

    #[test]
    fn environment_value_is_used_when_cli_value_is_absent() {
        assert_eq!(resolve_max_input_bytes(None, Some("32768")).unwrap(), 32768);
    }

    #[test]
    fn missing_values_use_the_default() {
        assert_eq!(
            resolve_max_input_bytes(None, None).unwrap(),
            DEFAULT_MAX_INPUT_BYTES
        );
    }

    #[test]
    fn invalid_and_small_values_are_rejected() {
        assert!(resolve_max_input_bytes(Some("nope"), None).is_err());
        assert!(resolve_max_input_bytes(Some("8191"), None).is_err());
        assert_eq!(
            resolve_max_input_bytes(Some("8192"), None).unwrap(),
            MIN_MAX_INPUT_BYTES
        );
    }
}
