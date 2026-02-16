const TRUNCATION_LENGTH: usize = 10_000;

#[derive(Clone, Debug)]
pub enum Entry {
    Output(String),
    SourceCode(String),
    Error(String),
}

pub fn format_history(log: &[Entry]) -> String {
    let mut result = String::from("<repl_history>\n");
    for entry in log {
        result.push_str(&format_entry(entry));
    }
    result.push_str("</repl_history>");
    result
}

fn format_entry(entry: &Entry) -> String {
    match entry {
        Entry::SourceCode(content) => {
            format!(
                "  <code lang=\"lua\">\n{}  </code>\n",
                indent_lines(content, "    ")
            )
        }
        Entry::Output(content) => {
            format!(
                "  <output>\n{}  </output>\n",
                indent_lines(&maybe_truncate(content), "    ")
            )
        }
        Entry::Error(content) => {
            format!(
                "  <error>\n{}  </error>\n",
                indent_lines(&maybe_truncate(content), "    ")
            )
        }
    }
}

fn indent_lines(content: &str, prefix: &str) -> String {
    content
        .lines()
        .map(|line| format!("{}{}\n", prefix, line))
        .collect()
}

fn maybe_truncate(content: &str) -> String {
    if content.len() > TRUNCATION_LENGTH {
        let mut truncated: String = content.chars().take(TRUNCATION_LENGTH).collect();
        truncated.push_str("...");
        truncated
    } else {
        content.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_history_produces_valid_xml_wrapper() {
        let result = format_history(&[]);
        assert_eq!(result, "<repl_history>\n</repl_history>");
    }

    #[test]
    fn scripts_wrapped_in_code_tags_with_lua_language() {
        let history = vec![Entry::SourceCode("print(1)".to_string())];
        let result = format_history(&history);

        assert_eq!(
            result,
            "<repl_history>\n  <code lang=\"lua\">\n    print(1)\n  </code>\n</repl_history>"
        );
    }

    #[test]
    fn outputs_wrapped_in_output_tags() {
        let history = vec![Entry::Output("hello world".to_string())];
        let result = format_history(&history);

        assert_eq!(
            result,
            "<repl_history>\n  <output>\n    hello world\n  </output>\n</repl_history>"
        );
    }

    #[test]
    fn multiline_content_indented_on_each_line() {
        let history = vec![Entry::SourceCode("x = 1\ny = 2\nz = 3".to_string())];
        let result = format_history(&history);

        assert_eq!(
            result,
            "<repl_history>\n  <code lang=\"lua\">\n    x = 1\n    y = 2\n    z = 3\n  </code>\n</repl_history>"
        );
    }

    #[test]
    fn entries_formatted_in_order() {
        let history = vec![
            Entry::SourceCode("first".to_string()),
            Entry::Output("second".to_string()),
            Entry::SourceCode("third".to_string()),
        ];
        let result = format_history(&history);

        let first_pos = result.find("first").unwrap();
        let second_pos = result.find("second").unwrap();
        let third_pos = result.find("third").unwrap();

        assert!(first_pos < second_pos);
        assert!(second_pos < third_pos);
    }

    #[test]
    fn alternating_scripts_and_outputs() {
        let history = vec![
            Entry::SourceCode("print('a')".to_string()),
            Entry::Output("a\n".to_string()),
            Entry::SourceCode("print('b')".to_string()),
            Entry::Output("b\n".to_string()),
        ];
        let result = format_history(&history);

        assert!(result.contains("<code lang=\"lua\">"));
        assert!(result.contains("<output>"));

        let code_count = result.matches("<code lang=\"lua\">").count();
        let output_count = result.matches("<output>").count();

        assert_eq!(code_count, 2);
        assert_eq!(output_count, 2);
    }

    #[test]
    fn output_truncation_at_10k_chars() {
        let long_content = "x".repeat(10_001);
        let history = vec![Entry::Output(long_content.clone())];
        let result = format_history(&history);

        assert!(result.contains("..."));
        assert!(!result.contains(&long_content));
    }

    #[test]
    fn output_at_exactly_10k_chars_not_truncated() {
        let exact_content = "x".repeat(10_000);
        let history = vec![Entry::Output(exact_content.clone())];
        let result = format_history(&history);

        assert!(!result.contains("..."));
        assert!(result.contains(&exact_content));
    }

    #[test]
    fn scripts_not_truncated_even_if_long() {
        let long_script = "x".repeat(10_001);
        let history = vec![Entry::SourceCode(long_script.clone())];
        let result = format_history(&history);

        assert!(result.contains(&long_script));
        assert!(!result.contains("..."));
    }
}
