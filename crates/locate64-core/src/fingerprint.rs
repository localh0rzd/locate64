//! Certificate fingerprints: what a Server logs and a client pins.
use sha2::{Digest, Sha256};
use std::fmt;

/// The SHA-256 fingerprint of a DER certificate. Any spelling parses (`AA:BB:..`,
/// lower case, with or without colons or spaces); it displays as `AA:BB:..`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Fingerprint([u8; 32]);

impl Fingerprint {
    pub fn of_der(der: &[u8]) -> Fingerprint {
        Fingerprint(Sha256::digest(der).into())
    }

    /// Exactly 64 hex digits, ignoring colons and whitespace.
    pub fn parse(text: &str) -> Result<Fingerprint, String> {
        let digits: Vec<u8> = text
            .chars()
            .filter(|c| !c.is_whitespace() && *c != ':')
            .map(|c| c.to_digit(16).map(|d| d as u8))
            .collect::<Option<_>>()
            .ok_or_else(|| format!("`{text}` is not a fingerprint: it has a non-hex character"))?;
        if digits.len() != 64 {
            return Err(format!(
                "`{text}` is not a SHA-256 fingerprint: expected 64 hex digits, found {}",
                digits.len()
            ));
        }
        let mut bytes = [0u8; 32];
        for (b, pair) in bytes.iter_mut().zip(digits.chunks(2)) {
            *b = pair[0] << 4 | pair[1];
        }
        Ok(Fingerprint(bytes))
    }
}

/// JSON: the `AA:BB:..` text, as the config file and the UI show it.
#[cfg(feature = "json")]
impl serde::Serialize for Fingerprint {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

#[cfg(feature = "json")]
impl<'de> serde::Deserialize<'de> for Fingerprint {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Fingerprint, D::Error> {
        let text = String::deserialize(d)?;
        Fingerprint::parse(&text).map_err(serde::de::Error::custom)
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, b) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(":")?;
            }
            write!(f, "{b:02X}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Fingerprint({self})")
    }
}
