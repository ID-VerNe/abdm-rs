use regex::Regex;

/// Case-insensitive wildcard matcher where `*` matches any sequence of characters.
/// Mirrors Kotlin `ir.amirab.util.wildcardMatch`.
pub fn wildcard_match(pattern: &str, input: &str) -> bool {
    let escaped_parts: Vec<String> = pattern.split('*').map(regex::escape).collect();
    let regex_str = format!("(?i){}", escaped_parts.join(".*"));
    Regex::new(&regex_str).is_ok_and(|re| re.is_match(input))
}
