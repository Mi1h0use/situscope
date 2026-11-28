//! Text decoding shared by the file readers.

/// EuroScope's files are Windows-1252 more often than UTF-8. Valid UTF-8 is
/// taken as is; anything else is read byte for byte as Latin-1, which agrees
/// with Windows-1252 on every accented letter these files use.
pub fn decode(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_and_latin1() {
        assert_eq!(decode("Montréal".as_bytes()), "Montréal");
        assert_eq!(decode(b"Montr\xE9al"), "Montréal");
    }
}
