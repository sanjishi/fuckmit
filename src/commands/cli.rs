use clap::{Parser, Subcommand};
use std::env;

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
