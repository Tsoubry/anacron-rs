use regex::Regex;
use std::error::Error;

pub fn match_rx(
    rx: &str,
    string: &mut str,
    n_sub: usize,
) -> Result<Option<Vec<String>>, Box<dyn Error>> {
    let re = Regex::new(rx)?;

    if let Some(captures) = re.captures(string) {
        let mut substrings = Vec::new();

        for i in 1..=n_sub {
            if let Some(m) = captures.get(i) {
                substrings.push(m.as_str().to_string());
            } else {
                return Err("Not enough capturing groups in regex".into());
            }
        }

        return Ok(Some(substrings));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_basic_match() {
        let mut test_string = "abc".to_string();
        let regex_pattern = "a(b)c";

        let result = match_rx(regex_pattern, &mut test_string, 1);
        assert!(result.is_ok());
        let substrings = result.unwrap().unwrap();
        assert_eq!(substrings, vec!["b".to_string()]);
    }

    #[test]
    fn test_no_match() {
        let mut test_string = "abbc".to_string();
        let regex_pattern = "a(b)c";

        let result = match_rx(regex_pattern, &mut test_string, 1);
        assert!(result.is_ok());
        assert!(result.unwrap().is_none());
    }

    #[test]
    fn test_multiple_substrings() {
        let mut test_string = "abc".to_string();
        let regex_pattern = "(a)(b)(c)";

        let result = match_rx(regex_pattern, &mut test_string, 3);
        assert!(result.is_ok());
        let substrings = result.unwrap().unwrap();
        assert_eq!(
            substrings,
            vec!["a".to_string(), "b".to_string(), "c".to_string()]
        );
    }

    #[test]
    fn test_error_case() {
        let mut test_string = "abc".to_string();
        let regex_pattern = "(a(b)c"; // Invalid regex

        let result = match_rx(regex_pattern, &mut test_string, 1);
        assert!(result.is_err());
    }
}
