const PRIVATE: &str = "Ответ остановлен. Обнаружены конфиденциальные данные.";
const MARKERS: &[&str] = &[
    "authorization",
    "bearer ",
    "basic ",
    "api_key",
    "api-key",
    "api.key",
    "apikey",
    "x-api-key",
    "token=",
    "token:",
    "token\"",
    "access_token",
    "access-token",
    "refresh_token",
    "password",
    "passphrase",
    "passwd",
    "secret",
    "sk-",
    "ghp_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "cookie:",
    "set-cookie",
    "-----begin",
    "eyjh",
    "x-amz-signature",
    "private_key",
    "privatekey",
    "private-key",
];

pub(crate) fn check(text: &str) -> Result<(), String> {
    let lower = text.to_ascii_lowercase();
    if MARKERS.iter().any(|m| lower.contains(m)) {
        return Err(PRIVATE.into());
    }
    Ok(())
}

pub(crate) fn credential_field(name: &str) -> bool {
    let key = name.to_ascii_lowercase().replace(['-', '_', '.'], "");
    matches!(key.as_str(), "auth" | "bearer" | "sessionid")
        || [
            "token",
            "apikey",
            "passphrase",
            "password",
            "passwd",
            "credential",
            "accesskey",
            "privatekey",
            "secret",
            "cookie",
            "authorization",
        ]
        .iter()
        .any(|field| key.contains(field))
}

#[derive(Default)]
pub(super) struct SafeText {
    tail: String,
    blocked: bool,
}

impl SafeText {
    pub(super) fn push(&mut self, chunk: &str) -> Result<String, String> {
        self.tail.push_str(chunk);
        if self.blocked || check(&self.tail).is_err() {
            self.blocked = true;
            self.tail.clear();
            return Err(PRIVATE.into());
        }
        let lower = self.tail.to_ascii_lowercase();
        let pending = MARKERS
            .iter()
            .filter_map(|m| (1..m.len()).rev().find(|&n| lower.ends_with(&m[..n])))
            .max()
            .unwrap_or(0);
        Ok(self.tail.drain(..self.tail.len() - pending).collect())
    }

    pub(super) fn finish(self) -> Result<String, String> {
        if self.blocked {
            return Err(PRIVATE.into());
        }
        Ok(self.tail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn holds_credential_prefixes_before_delivery_or_cancellation() {
        for raw in [
            "Authorization: Bearer test-private",
            "api_key=test-private",
            "sk-proj-1111111111111111111111111111111111",
            "token=private",
            "secret: private",
            "Bearer xyz",
            "ghp_test-private",
        ] {
            for split in 1..raw.len() {
                let mut stream = SafeText::default();
                assert_eq!(stream.push("Статус. ").unwrap(), "Статус. ");
                let mut visible = String::new();
                for part in [&raw[..split], &raw[split..]] {
                    if let Ok(s) = stream.push(part) {
                        visible.push_str(&s)
                    }
                }
                assert!(visible.is_empty(), "{raw} split {split}: {visible}");
                assert!(stream.finish().is_err());
            }
        }
    }

    #[test]
    fn immediate_russian_text_and_code_survive_split_tokens() {
        let mut stream = SafeText::default();
        assert_eq!(stream.push("Доступные").unwrap(), "Доступные");
        assert_eq!(
            stream.push(" действия в `_links` [1].").unwrap(),
            " действия в `_links` [1]."
        );
        assert_eq!(stream.finish().unwrap(), "");
    }
}
