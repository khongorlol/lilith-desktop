//! i18n.js tables (generated from lilith-pet/i18n.js: `node -e` in docs/RELEASE.md), {name} placeholders, English fallback.
use serde_json::Value;
use std::sync::OnceLock;

fn table() -> &'static Value {
    static T: OnceLock<Value> = OnceLock::new();
    T.get_or_init(|| serde_json::from_str(include_str!("i18n.json")).expect("i18n.json"))
}

pub fn t(lang: &str, key: &str, vars: &[(&str, &str)]) -> String {
    let s = table().get(lang).and_then(|l| l.get(key)).or_else(|| table()["en"].get(key)).and_then(Value::as_str).unwrap_or(key);
    let mut out = s.to_owned();
    for (k, v) in vars { out = out.replace(&format!("{{{k}}}"), v); }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn falls_back_and_fills() {
        assert_eq!(super::t("en", "mood.hmph", &[]), "...Hmph.");
        assert_eq!(super::t("xx", "mood.hmph", &[]), "...Hmph.");
        assert_eq!(super::t("en", "milestone.days", &[("n", "7")]), "7 days together today~ Lilith counted every single one.");
        assert_eq!(super::t("en", "no.such", &[]), "no.such");
        assert!(super::t("zh-HK", "mood.hmph", &[]).contains('哼'));
    }
}
