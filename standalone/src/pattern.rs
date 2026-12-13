//! Masked code signatures. A missing or ambiguous match always fails closed.
#[derive(Debug, Clone)]
pub struct Pattern(Vec<Option<u8>>);
impl Pattern {
    pub fn parse(text: &str) -> Result<Self, String> {
        let bytes = text
            .split_whitespace()
            .map(|s| {
                if matches!(s, "?" | "??") {
                    Ok(None)
                } else {
                    u8::from_str_radix(s, 16)
                        .map(Some)
                        .map_err(|_| "invalid code pattern".to_owned())
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        if bytes.is_empty() || bytes.iter().all(Option::is_none) {
            return Err("empty or unbounded pattern".into());
        }
        Ok(Self(bytes))
    }
    pub fn unique(&self, bytes: &[u8]) -> Result<usize, String> {
        let mut matches = bytes
            .windows(self.0.len())
            .enumerate()
            .filter(|(_, w)| {
                self.0
                    .iter()
                    .zip(w.iter())
                    .all(|(a, b)| a.is_none_or(|a| a == *b))
            })
            .map(|(i, _)| i);
        let result = matches.next().ok_or("code signature missing")?;
        if matches.next().is_some() {
            return Err("code signature ambiguous".into());
        }
        Ok(result)
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn unique_only_and_relocated() {
        let p = super::Pattern::parse("12 ?? 34").unwrap();
        assert_eq!(p.unique(&[0, 0x12, 0x56, 0x34]).unwrap(), 1);
        assert!(p.unique(&[0x12, 0, 0x34, 0x12, 1, 0x34]).is_err());
        assert!(p.unique(&[0; 4]).is_err());
        assert!(super::Pattern::parse("?? ??").is_err());
    }
}
