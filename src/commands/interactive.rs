use anyhow::Result;
use console::style;
use std::collections::HashSet;
use std::fmt;

/// Wrapper for commit message display
#[derive(Clone)]
struct CommitMessageItem {
    message: String,
}

impl CommitMessageItem {
    fn new(message: String) -> Self {
        Self { message }
    }

    fn format_first_line(&self) -> String {
        let lines: Vec<&str> = self.message.lines().collect();
        let first_line = lines.first().unwrap_or(&"");

        // Parse conventional commit format
        if let Some((type_scope, desc)) = first_line.split_once(':') {
            let type_scope = type_scope.trim();
            let desc = desc.trim();

            // Color code by type
            let colored_type = if type_scope.starts_with("feat") {
                style(type_scope).green().bold()
            } else if type_scope.starts_with("fix") {
                style(type_scope).red().bold()
            } else if type_scope.starts_with("docs") {
                style(type_scope).blue().bold()
            } else if type_scope.starts_with("refactor") {
                style(type_scope).yellow().bold()
            } else if type_scope.starts_with("test") {
                style(type_scope).magenta().bold()
            } else {
                style(type_scope).white().bold()
            };

            format!("{}: {}", colored_type, style(desc).white())
        } else {
            style(first_line).white().to_string()
        }
    }
}

impl fmt::Display for CommitMessageItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.format_first_line())
    }
}

/// Interactive selector for commit message candidates
pub struct InteractiveSelector {
    candidates: Vec<String>,
}

impl InteractiveSelector {
    /// Create a new interactive selector with candidates
    pub fn new(candidates: Vec<String>) -> Self {
        Self { candidates }
    }

    /// Deduplicate candidates to remove identical messages
    pub fn deduplicate(candidates: Vec<String>) -> Vec<String> {
        let mut unique_candidates = Vec::new();
        let mut seen = HashSet::new();

        for candidate in candidates {
            let normalized = candidate.trim().to_lowercase();
            if seen.insert(normalized) {
                unique_candidates.push(candidate);
            }
        }

        unique_candidates
    }

    /// Display candidates and allow user to select one
    pub fn select_candidate(&self) -> Result<Option<String>> {
        if self.candidates.is_empty() {
            return Ok(None);
        }

        // Check if we're in a TTY environment
        if !console::Term::stdout().is_term() {
            println!(
                "Interactive mode not available in non-TTY environment. Using first candidate."
            );
            return Ok(Some(self.candidates[0].clone()));
        }

        println!(
            "\n{}",
            style("Generated commit message candidates:").bold().cyan()
        );
        println!();

        let term = console::Term::stderr();
        let mut current_idx = 0;
        let num_candidates = self.candidates.len();
        let total_items = num_candidates + 2; // +2 for regenerate and cancel options

        loop {
            // Clear screen and redraw
            term.clear_screen()?;

            println!(
                "{}",
                style("Generated commit message candidates:").bold().cyan()
            );
            println!();

            // Display all items
            for (i, msg) in self.candidates.iter().enumerate() {
                let item = CommitMessageItem::new(msg.clone());
                if i == current_idx {
                    // Highlighted item - show first line in bold and full details
                    println!(
                        "{} {}",
                        style("❯").green().bold(),
                        style(item.format_first_line()).bold()
                    );

                    // Show full message details with indentation
                    let lines: Vec<&str> = msg.lines().collect();
                    if lines.len() > 1 {
                        println!();
                        for line in lines.iter().skip(1) {
                            println!("  {}", style(line).dim());
                        }
                        println!();
                    }
                } else {
                    // Non-highlighted - show only first line
                    println!("  {}", item.format_first_line());
                }
            }

            // Show regenerate option
            if current_idx == num_candidates {
                println!(
                    "{} {}",
                    style("❯").green().bold(),
                    style("↻ Regenerate candidates").bold()
                );
            } else {
                println!("  {}", style("↻ Regenerate candidates").dim());
            }

            // Show cancel option
            if current_idx == num_candidates + 1 {
                println!("{} {}", style("❯").green().bold(), style("✗ Cancel").bold());
            } else {
                println!("  {}", style("✗ Cancel").dim());
            }

            println!();
            println!(
                "{}",
                style("Use ↑↓ to navigate, Enter to select, Esc to cancel").dim()
            );

            // Read key input
            let key = term.read_key()?;
            match key {
                console::Key::ArrowUp => {
                    if current_idx > 0 {
                        current_idx -= 1;
                    } else {
                        current_idx = total_items - 1;
                    }
                }
                console::Key::ArrowDown => {
                    if current_idx < total_items - 1 {
                        current_idx += 1;
                    } else {
                        current_idx = 0;
                    }
                }
                console::Key::Enter => {
                    term.clear_screen()?;

                    if current_idx < num_candidates {
                        // Selected a commit message
                        return Ok(Some(self.candidates[current_idx].clone()));
                    } else if current_idx == num_candidates {
                        // Regenerate
                        return Ok(None);
                    } else {
                        // Cancel
                        println!("{}", style("Cancelled.").yellow());
                        return Ok(None);
                    }
                }
                console::Key::Escape | console::Key::Char('q') => {
                    term.clear_screen()?;
                    println!("{}", style("Cancelled.").yellow());
                    return Ok(None);
                }
                _ => {}
            }
        }
    }
}

/// Check if interactive mode is available (TTY environment)
pub fn is_interactive_available() -> bool {
    console::Term::stdout().is_term()
}

/// Display a warning when interactive mode is requested but not available
pub fn warn_non_interactive() {
    eprintln!(
        "{}",
        style("Warning: Interactive mode not available in non-TTY environment.")
            .yellow()
            .bold()
    );
    eprintln!(
        "{}",
        style("Falling back to non-interactive mode.").yellow()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_deduplicate() {
        let candidates = vec![
            "feat: add feature".to_string(),
            "feat: add feature".to_string(),
            "fix: bug fix".to_string(),
            "FEAT: ADD FEATURE".to_string(), // Should be considered duplicate
        ];

        let unique = InteractiveSelector::deduplicate(candidates);
        assert_eq!(unique.len(), 2);
        assert_eq!(unique[0], "feat: add feature");
        assert_eq!(unique[1], "fix: bug fix");
    }

    #[test]
    fn test_deduplicate_empty() {
        let candidates: Vec<String> = vec![];
        let unique = InteractiveSelector::deduplicate(candidates);
        assert_eq!(unique.len(), 0);
    }

    #[test]
    fn test_deduplicate_all_unique() {
        let candidates = vec![
            "feat: feature 1".to_string(),
            "feat: feature 2".to_string(),
            "fix: bug fix".to_string(),
        ];

        let unique = InteractiveSelector::deduplicate(candidates.clone());
        assert_eq!(unique.len(), 3);
    }
}
