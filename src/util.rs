use std::time::{SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use subtle::ConstantTimeEq;

/// Unix time in seconds.
pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs())
}

/// `2026-12-23` for a Unix time, in UTC.
pub fn date(seconds: u64) -> String {
    // Howard Hinnant's algorithm for the civil date, on years that begin in March.
    let days = seconds / 86_400 + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let (day, month) = (day - (153 * month + 2) / 5 + 1, if month < 10 { month + 3 } else { month - 9 });
    format!("{:04}-{month:02}-{day:02}", era * 400 + year + u64::from(month <= 2))
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).expect("the operating system provides randomness");
    bytes
}

/// URL-safe random text carrying `N` bytes of entropy.
pub fn random_token<const N: usize>() -> String {
    encode(random_bytes::<N>())
}

pub fn encode(bytes: impl AsRef<[u8]>) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Reads an answer from a server we do not control, which must not be able to fill the memory.
pub async fn read_at_most(mut answer: reqwest::Response, limit: usize) -> anyhow::Result<Vec<u8>> {
    let mut body = Vec::new();
    while let Some(chunk) = answer.chunk().await? {
        anyhow::ensure!(body.len() + chunk.len() <= limit, "the answer is larger than {} KB", limit / 1024);
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Compares secrets without revealing through timing how many characters match.
pub fn same_secret(left: &str, right: &str) -> bool {
    left.as_bytes().ct_eq(right.as_bytes()).into()
}

#[cfg(test)]
mod tests {
    use super::date;

    #[test]
    fn dates_are_right_around_leap_days() {
        let expected =
            [(0, "1970-01-01"), (951_782_400, "2000-02-29"), (1_709_251_200, "2024-03-01"), (1_798_761_599, "2026-12-31")];
        for (seconds, text) in expected {
            assert_eq!(date(seconds), text);
        }
    }
}
