//! The subset of Semantic Versioning 2.0 the update path needs.
//!
//! Ported one-to-one from `octopad_update/semver.py` so a tag that the Python
//! updater accepts is accepted here as well.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SemverError {
    NotAVersion,
}

impl std::fmt::Display for SemverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("not a version")
    }
}

impl std::error::Error for SemverError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub prerelease: Vec<String>,
    /// Build metadata, kept because `+dev` marks a development build.
    pub build: Option<String>,
}

impl Version {
    pub fn parse(text: &str) -> Result<Self, SemverError> {
        let text = text.trim();
        let (core, rest) = split_core(text)?;
        let (prerelease, build) = match rest.split_once('+') {
            Some((pre, build)) => (pre, Some(build)),
            None => (rest, None),
        };

        let prerelease = match prerelease.strip_prefix('-') {
            Some(ids) => {
                if ids.is_empty() {
                    return Err(SemverError::NotAVersion);
                }
                let parts: Vec<&str> = ids.split('.').collect();
                if parts.iter().any(|part| !identifier_ok(part)) {
                    return Err(SemverError::NotAVersion);
                }
                parts.into_iter().map(str::to_owned).collect()
            }
            None if prerelease.is_empty() => Vec::new(),
            None => return Err(SemverError::NotAVersion),
        };

        if let Some(build) = build
            && (build.is_empty()
                || !build.split('.').all(|part| {
                    !part.is_empty()
                        && part
                            .chars()
                            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
                }))
        {
            return Err(SemverError::NotAVersion);
        }

        Ok(Self {
            major: core.0,
            minor: core.1,
            patch: core.2,
            prerelease,
            build: build.map(str::to_owned),
        })
    }
}

/// Sort key: core numbers, "is a release", then prerelease identifiers with
/// numeric ones sorting numerically and below alphanumeric ones.
type VersionKey = (u64, u64, u64, bool, Vec<(u8, u64, String)>);

impl Version {
    fn key(&self) -> VersionKey {
        // Numeric identifiers sort numerically and below alphanumeric ones; a
        // release (no prerelease) sorts above any of its prereleases.
        let ids = self
            .prerelease
            .iter()
            .map(|part| match part.parse::<u64>() {
                Ok(number) => (0, number, String::new()),
                Err(_) => (1, 0, part.clone()),
            })
            .collect();
        (
            self.major,
            self.minor,
            self.patch,
            self.prerelease.is_empty(),
            ids,
        )
    }

    pub fn is_newer_than(&self, other: &Self) -> bool {
        self.key() > other.key()
    }

    pub fn is_dev(&self) -> bool {
        self.prerelease.join(".").starts_with("0.dev") || self.build.as_deref() == Some("dev")
    }
}

fn split_core(text: &str) -> Result<((u64, u64, u64), &str), SemverError> {
    let bytes = text.as_bytes();
    let mut index = 0;
    let mut numbers = [0u64; 3];
    for (field, slot) in numbers.iter_mut().enumerate() {
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index == start {
            return Err(SemverError::NotAVersion);
        }
        *slot = text[start..index]
            .parse()
            .map_err(|_| SemverError::NotAVersion)?;
        if field < 2 {
            if bytes.get(index) != Some(&b'.') {
                return Err(SemverError::NotAVersion);
            }
            index += 1;
        }
    }
    Ok(((numbers[0], numbers[1], numbers[2]), &text[index..]))
}

fn identifier_ok(part: &str) -> bool {
    !part.is_empty()
        && part
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
}

pub fn parse(text: &str) -> Result<Version, SemverError> {
    Version::parse(text)
}

pub fn compare(left: &str, right: &str) -> Result<std::cmp::Ordering, SemverError> {
    Ok(Version::parse(left)?
        .key()
        .cmp(&Version::parse(right)?.key()))
}

pub fn is_newer(candidate: &str, current: &str) -> Result<bool, SemverError> {
    Ok(compare(candidate, current)? == std::cmp::Ordering::Greater)
}

pub fn is_dev(text: &str) -> Result<bool, SemverError> {
    Ok(Version::parse(text)?.is_dev())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering;

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap_or_else(|_| panic!("{text} should parse"))
    }

    #[test]
    fn parses_core_fields() {
        let parsed = version("2.9.2");
        assert_eq!((parsed.major, parsed.minor, parsed.patch), (2, 9, 2));
        assert!(parsed.prerelease.is_empty());
    }

    #[test]
    fn parses_prerelease_and_build() {
        let parsed = version("1.0.0-rc.1+build.42");
        assert_eq!(parsed.prerelease, ["rc", "1"]);
        assert_eq!(parsed.major, 1);
    }

    #[test]
    fn rejects_malformed_versions() {
        for text in ["", "1", "1.2", "1.2.3.4", "v1.2.3", "1.2.x", "1.2.3-"] {
            assert!(Version::parse(text).is_err(), "{text} should not parse");
        }
    }

    #[test]
    fn orders_by_core_then_prerelease() {
        assert_eq!(compare("2.10.0", "2.9.9").unwrap(), Ordering::Greater);
        assert_eq!(compare("2.9.2", "2.9.2").unwrap(), Ordering::Equal);
        assert_eq!(compare("1.0.0-rc.1", "1.0.0").unwrap(), Ordering::Less);
        assert_eq!(
            compare("1.0.0-alpha.1", "1.0.0-alpha.2").unwrap(),
            Ordering::Less
        );
        assert_eq!(
            compare("1.0.0-alpha.2", "1.0.0-alpha.10").unwrap(),
            Ordering::Less
        );
        // Numeric identifiers sort below alphanumeric ones.
        assert_eq!(compare("1.0.0-1", "1.0.0-alpha").unwrap(), Ordering::Less);
    }

    #[test]
    fn detects_newer_versions() {
        assert!(is_newer("2.10.0", "2.9.2").unwrap());
        assert!(!is_newer("2.9.2", "2.9.2").unwrap());
        assert!(!is_newer("2.9.1", "2.9.2").unwrap());
    }

    #[test]
    fn detects_development_builds() {
        assert!(is_dev("0.1.0-0.dev").unwrap());
        assert!(is_dev("0.1.0-0.dev.3").unwrap());
        assert!(is_dev("1.0.0+dev").unwrap());
        assert!(!is_dev("0.1.0").unwrap());
        assert!(!is_dev("0.1.0-dev").unwrap());
    }
}
