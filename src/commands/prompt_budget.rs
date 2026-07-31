use anyhow::{bail, Result};

const CONTEXT_TRUNCATED_MARKER: &str = "\n...[context truncated]";
const DIFF_TRUNCATED_MARKER: &str = "\n...[diff truncated]";

const USER_PREFIX: &str = "Please generate a commit message for the following changes:";
const CONTEXT_LABEL: &str = "\n\nAdditional context about these changes:\n";
const DIFF_PREFIX: &str = "\n\n```diff\n";
const DIFF_SUFFIX: &str = "\n```";
const MAX_CONTEXT_SECTION_BYTES: usize = 2_048;
const MIN_INPUT_BYTES: usize = 8_192;

#[derive(Debug)]
pub struct BudgetedPrompt {
    pub system: String,
    pub user: String,
    pub original_bytes: usize,
    pub final_bytes: usize,
    pub context_truncated: bool,
    pub diff_truncated: bool,
}

pub fn build_budgeted_prompt(
    system: String,
    context: Option<&str>,
    diff: &str,
    max_bytes: usize,
) -> Result<BudgetedPrompt> {
    if max_bytes < MIN_INPUT_BYTES {
        bail!("Maximum input bytes must be at least {}", MIN_INPUT_BYTES);
    }

    let complete_user = create_user_prompt(diff, context);
    let original_bytes = system.len() + complete_user.len();
    if original_bytes <= max_bytes {
        return Ok(BudgetedPrompt {
            system,
            user: complete_user,
            original_bytes,
            final_bytes: original_bytes,
            context_truncated: false,
            diff_truncated: false,
        });
    }

    let fixed_without_sections =
        system.len() + USER_PREFIX.len() + DIFF_PREFIX.len() + DIFF_SUFFIX.len();
    let diff_marker_bytes = if diff.is_empty() {
        0
    } else {
        DIFF_TRUNCATED_MARKER.len()
    };

    if fixed_without_sections + diff_marker_bytes > max_bytes {
        bail!("Fixed prompt content cannot fit within the input byte budget");
    }

    let context_budget = max_bytes
        .saturating_sub(fixed_without_sections + diff_marker_bytes)
        .min(MAX_CONTEXT_SECTION_BYTES);
    let (context_section, context_truncated) = render_context(context, context_budget);
    let fixed_user_bytes =
        USER_PREFIX.len() + context_section.len() + DIFF_PREFIX.len() + DIFF_SUFFIX.len();
    let diff_capacity = max_bytes
        .checked_sub(system.len() + fixed_user_bytes)
        .ok_or_else(|| {
            anyhow::anyhow!("Fixed prompt content cannot fit within the input byte budget")
        })?;

    let (diff_content, diff_truncated) = if diff.len() <= diff_capacity {
        (diff.to_string(), false)
    } else {
        if diff_capacity < DIFF_TRUNCATED_MARKER.len() {
            bail!("Diff truncation marker cannot fit within the input byte budget");
        }

        let prefix = utf8_prefix(diff, diff_capacity - DIFF_TRUNCATED_MARKER.len());
        (format!("{}{}", prefix, DIFF_TRUNCATED_MARKER), true)
    };

    let user = format!(
        "{}{}{}{}{}",
        USER_PREFIX, context_section, DIFF_PREFIX, diff_content, DIFF_SUFFIX
    );
    let final_bytes = system.len() + user.len();
    if final_bytes > max_bytes {
        bail!("Budgeted prompt exceeds the input byte budget");
    }

    Ok(BudgetedPrompt {
        system,
        user,
        original_bytes,
        final_bytes,
        context_truncated,
        diff_truncated,
    })
}

pub(crate) fn create_user_prompt(diff: &str, additional_context: Option<&str>) -> String {
    let mut prompt = String::from(USER_PREFIX);

    if let Some(context) = additional_context {
        prompt.push_str(CONTEXT_LABEL);
        prompt.push_str(context);
    }

    prompt.push_str(DIFF_PREFIX);
    prompt.push_str(diff);
    prompt.push_str(DIFF_SUFFIX);
    prompt
}

fn render_context(context: Option<&str>, budget: usize) -> (String, bool) {
    let Some(context) = context else {
        return (String::new(), false);
    };

    let complete = format!("{}{}", CONTEXT_LABEL, context);
    if complete.len() <= budget {
        return (complete, false);
    }

    let minimum = CONTEXT_LABEL.len() + CONTEXT_TRUNCATED_MARKER.len();
    if budget < minimum {
        return (String::new(), true);
    }

    let retained = utf8_prefix(context, budget - minimum);
    (
        format!("{}{}{}", CONTEXT_LABEL, retained, CONTEXT_TRUNCATED_MARKER),
        true,
    )
}

fn utf8_prefix(value: &str, max_bytes: usize) -> &str {
    let mut end = value.len().min(max_bytes);
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}

#[cfg(test)]
mod tests {
    use super::{
        build_budgeted_prompt, create_user_prompt, CONTEXT_TRUNCATED_MARKER, DIFF_TRUNCATED_MARKER,
    };

    const BUDGET: usize = 8_192;

    fn total_bytes(prompt: &super::BudgetedPrompt) -> usize {
        prompt.system.len() + prompt.user.len()
    }

    #[test]
    fn fitting_prompt_is_byte_for_byte_identical_below_and_at_budget() {
        let system = "system rules ".repeat(700);
        let context = Some("context");
        let diff = "diff";
        let complete = create_user_prompt(diff, context);
        let exact_budget = system.len() + complete.len();

        for budget in [exact_budget + 1, exact_budget] {
            let prompt = build_budgeted_prompt(system.clone(), context, diff, budget).unwrap();
            assert_eq!(prompt.user, complete);
            assert_eq!(prompt.original_bytes, exact_budget);
            assert_eq!(prompt.final_bytes, exact_budget);
            assert!(!prompt.context_truncated);
            assert!(!prompt.diff_truncated);
        }
    }

    #[test]
    fn truncated_prompt_never_exceeds_budget() {
        let prompt = build_budgeted_prompt(
            "system".to_string(),
            Some(&"context ".repeat(2_000)),
            &"diff ".repeat(2_000),
            BUDGET,
        )
        .unwrap();

        assert!(total_bytes(&prompt) <= BUDGET);
        assert!(prompt.context_truncated);
        assert!(prompt.diff_truncated);
    }

    #[test]
    fn huge_context_keeps_diff_prefix_and_marker() {
        let prompt = build_budgeted_prompt(
            "system".to_string(),
            Some(&"context ".repeat(2_000)),
            "important diff prefix",
            BUDGET,
        )
        .unwrap();

        assert!(prompt.context_truncated);
        assert!(prompt.user.contains("important diff prefix"));
        assert!(!prompt.user.contains(DIFF_TRUNCATED_MARKER));
    }

    #[test]
    fn huge_diff_has_a_marker() {
        let prompt =
            build_budgeted_prompt("system".to_string(), None, &"diff ".repeat(3_000), BUDGET)
                .unwrap();

        assert!(prompt.diff_truncated);
        assert!(prompt.user.contains(DIFF_TRUNCATED_MARKER));
        assert!(total_bytes(&prompt) <= BUDGET);
    }

    #[test]
    fn diff_can_be_reduced_to_only_the_marker() {
        let system_bytes = BUDGET
            - super::USER_PREFIX.len()
            - super::DIFF_PREFIX.len()
            - super::DIFF_SUFFIX.len()
            - DIFF_TRUNCATED_MARKER.len();
        let prompt =
            build_budgeted_prompt("s".repeat(system_bytes), None, &"diff ".repeat(100), BUDGET)
                .unwrap();

        assert!(prompt.diff_truncated);
        assert!(prompt.user.contains(&format!(
            "{}{}{}",
            super::DIFF_PREFIX,
            DIFF_TRUNCATED_MARKER,
            super::DIFF_SUFFIX
        )));
        assert_eq!(total_bytes(&prompt), BUDGET);
    }

    #[test]
    fn context_section_can_be_omitted() {
        let system = "s".repeat(8_100);
        let fixed_without_context = system.len()
            + super::USER_PREFIX.len()
            + super::DIFF_PREFIX.len()
            + super::DIFF_SUFFIX.len()
            + DIFF_TRUNCATED_MARKER.len();
        let prompt = build_budgeted_prompt(
            system,
            Some("context"),
            "diff",
            BUDGET.max(fixed_without_context),
        )
        .unwrap();
        assert!(prompt.context_truncated);
        assert!(!prompt
            .user
            .contains("Additional context about these changes:"));
        assert!(total_bytes(&prompt) <= BUDGET.max(fixed_without_context));
    }

    #[test]
    fn utf8_prefix_does_not_split_a_character() {
        let prompt =
            build_budgeted_prompt("system".to_string(), None, &"🙂".repeat(3_000), BUDGET).unwrap();

        let diff_start = prompt.user.find("```diff\n").unwrap() + "```diff\n".len();
        let retained = &prompt.user[diff_start..prompt.user.len() - "\n```".len()];
        let without_marker = retained.trim_end_matches(DIFF_TRUNCATED_MARKER);
        assert!(without_marker.is_char_boundary(without_marker.len()));
        assert!(total_bytes(&prompt) <= BUDGET);
    }

    #[test]
    fn marker_and_budget_minus_one_are_handled() {
        let system = "system ".repeat(1_150);
        let diff = &"diff".repeat(100);
        let complete = create_user_prompt(diff, None);
        let exact = system.len() + complete.len();
        let prompt = build_budgeted_prompt(system, None, diff, exact - 1).unwrap();

        assert!(prompt.diff_truncated);
        assert!(prompt.user.contains(DIFF_TRUNCATED_MARKER));
        assert!(prompt.final_bytes < exact);
    }

    #[test]
    fn fixed_content_failure_happens_before_returning_prompt() {
        let result = build_budgeted_prompt("x".repeat(BUDGET), None, "diff", BUDGET);

        assert!(result.is_err());
    }

    #[test]
    fn context_marker_is_used_when_context_is_truncated() {
        let prompt = build_budgeted_prompt(
            "system".to_string(),
            Some(&"context ".repeat(2_000)),
            "diff",
            BUDGET,
        )
        .unwrap();

        assert!(prompt.context_truncated);
        assert!(prompt.user.contains(CONTEXT_TRUNCATED_MARKER));
    }
}
