pub fn credential_field(name: &str) -> bool {
    let key = name
        .trim()
        .to_ascii_lowercase()
        .replace(['-', '_', '.'], "");
    matches!(
        key.as_str(),
        "auth" | "bearer" | "pwd" | "sessionid" | "sig" | "signature"
    ) || [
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
        "amzsignature",
    ]
    .iter()
    .any(|field| key.contains(field))
}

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

const FIELDS: &[&str] = &["token", "cookie", "pwd"];

pub fn check(text: &str) -> Result<(), String> {
    let lower = text.to_ascii_lowercase();
    if MARKERS.iter().any(|&marker| {
        lower
            .match_indices(marker)
            .any(|(i, _)| marker != "sk-" || !lower[..i].ends_with(char::is_alphanumeric))
    }) || FIELDS.iter().any(|&name| {
        lower.match_indices(name).any(|(i, _)| {
            lower[i + name.len()..]
                .trim_start()
                .starts_with(['=', ':', '"', '\''])
        })
    }) {
        return Err(PRIVATE.into());
    }
    Ok(())
}

#[derive(Default)]
pub struct SafeText {
    tail: String,
    blocked: bool,
}

impl SafeText {
    pub fn push(&mut self, chunk: &str) -> Result<String, String> {
        self.tail.push_str(chunk);
        if self.blocked || check(&self.tail).is_err() {
            self.blocked = true;
            self.tail.clear();
            return Err(PRIVATE.into());
        }
        let lower = self.tail.to_ascii_lowercase();
        let pending = if let Some(prefix) = FIELDS
            .iter()
            .find_map(|&field| lower.trim_end().strip_suffix(field))
        {
            lower.len() - prefix.len()
        } else {
            MARKERS
                .iter()
                .filter_map(|m| (1..m.len()).rev().find(|&n| lower.ends_with(&m[..n])))
                .max()
                .unwrap_or(0)
        };
        Ok(self.tail.drain(..self.tail.len() - pending).collect())
    }

    pub fn finish(self) -> Result<String, String> {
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
            "token = qa-value",
            "cookie = sid=qa-value",
            "Cookie\" : \"sid=qa-value",
            "ToKen  \t: qa-value",
            "token' : 'qa-value'",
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
