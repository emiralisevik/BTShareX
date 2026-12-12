//! ShareX template functions. Substitution results are data, never re-parsed as templates.
use super::{err, R};
use base64::Engine;
use rand::seq::SliceRandom;
use reqwest::header::HeaderMap;
use std::sync::LazyLock;
use sxd_xpath::{Context, Factory};

#[derive(Clone, Copy, Default)]
pub(super) enum Encoding {
    #[default]
    Plain,
    Url,
    Json,
    Xml,
}
#[derive(Clone, Copy, Default)]
pub(super) struct Env<'a> {
    pub input: &'a str,
    pub filename: &'a str,
    pub response: &'a str,
    pub response_url: &'a str,
    pub headers: Option<&'a HeaderMap>,
    pub encoding: Encoding,
}
impl Env<'_> {
    fn encoded(&self, s: &str) -> String {
        match self.encoding {
            Encoding::Plain => s.into(),
            Encoding::Url => urlencoding::encode(s).into_owned(),
            Encoding::Xml => quick_xml::escape::escape(s).into_owned(),
            Encoding::Json => {
                let quoted = serde_json::Value::String(s.into()).to_string();
                quoted[1..quoted.len() - 1].into()
            }
        }
    }
    pub fn render(&self, template: &str) -> R<String> {
        static OLD: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r"(?i)\$(json|xml|regex|responseurl|response|input|filename|header|base64|random|select|inputbox|outputbox)(:[^$\r\n]*)?\$").expect("static legacy token")
        });
        let template = OLD.replace_all(template, "{${1}${2}}");
        let mut rest = template.as_ref();
        self.segment(&mut rest, 0)
    }
    fn segment(&self, rest: &mut &str, depth: usize) -> R<String> {
        if depth > 64 {
            return Err("Custom uploader template exceeds 64 nested functions".into());
        }
        let mut out = String::new();
        while let Some(c) = rest.chars().next() {
            if depth > 0 && matches!(c, '|' | '}') {
                break;
            }
            *rest = &rest[c.len_utf8()..];
            if c == '\\' {
                if let Some(next) = rest
                    .chars()
                    .next()
                    .filter(|v| matches!(v, '{' | '}' | '|' | '\\' | ':'))
                {
                    // Preserve JSON's backslash pair in literal body text.
                    if next == '\\' && depth == 0 && matches!(self.encoding, Encoding::Json) {
                        out.push('\\')
                    }
                    out.push(next);
                    *rest = &rest[next.len_utf8()..];
                    continue;
                }
            }
            if c == '{' {
                let n = rest.bytes().take_while(u8::is_ascii_alphanumeric).count();
                if n > 0 && matches!(rest.as_bytes().get(n), Some(b':' | b'}')) {
                    let name = &rest[..n];
                    *rest = &rest[n..];
                    let mut args = Vec::new();
                    if rest.starts_with(':') {
                        loop {
                            *rest = &rest[1..];
                            args.push(self.segment(rest, depth + 1)?);
                            if !rest.starts_with('|') {
                                break;
                            }
                        }
                    }
                    *rest = rest
                        .strip_prefix('}')
                        .ok_or_else(|| format!("Missing closing brace in {{{name}}}"))?;
                    out.push_str(&self.call(name, &args)?);
                    continue;
                }
            }
            out.push(c);
        }
        Ok(out)
    }
    fn call(&self, name: &str, a: &[String]) -> R<String> {
        let first = || {
            a.first()
                .map(String::as_str)
                .ok_or_else(|| format!("{name} requires an argument"))
        };
        let source_path = || -> R<(&str, &str)> {
            if let Some(path) = a.get(1) {
                Ok((first()?, path))
            } else {
                Ok((self.response, first()?))
            }
        };
        Ok(match name.to_ascii_lowercase().as_str() {
            "input" => self.encoded(self.input),
            "filename" => self.encoded(self.filename),
            "response" => self.response.into(),
            "responseurl" => self.response_url.into(),
            "header" => {
                let key = first()?;
                self.headers
                    .and_then(|h| h.get(key))
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .into()
            }
            "outputbox" | "output" => String::new(),
            "inputbox" | "prompt" => a.get(1).cloned().unwrap_or_default(),
            "select" => first()?.into(),
            "random" => a
                .choose(&mut rand::thread_rng())
                .ok_or("random requires choices")?
                .clone(),
            "base64" => base64::engine::general_purpose::STANDARD.encode(first()?),
            "json" => {
                let (input, path) = source_path()?;
                if input.is_empty() || path.is_empty() {
                    return Ok(String::new());
                }
                let value: serde_json::Value = serde_json::from_str(input)
                    .map_err(|e| format!("Invalid JSON in template: {e}"))?;
                let full = if path.starts_with('$') {
                    path.into()
                } else if path.starts_with(['[', '.']) {
                    format!("${path}")
                } else {
                    format!("$.{path}")
                };
                let query = serde_json_path::JsonPath::parse(&full)
                    .map_err(|e| format!("Invalid JSONPath {path}: {e}"))?;
                let nodes = query.query(&value);
                let mut selected = nodes.all().into_iter();
                let result = match selected.next() {
                    None | Some(serde_json::Value::Null) => String::new(),
                    Some(serde_json::Value::String(s)) => s.clone(),
                    Some(v) => v.to_string(),
                };
                if selected.next().is_some() {
                    return Err(format!("JSONPath {path} selected more than one result"));
                }
                result
            }
            "xml" => {
                let (input, path) = source_path()?;
                if input.is_empty() || path.is_empty() {
                    return Ok(String::new());
                }
                let package =
                    sxd_document::parser::parse(input).map_err(|e| format!("Invalid XML: {e}"))?;
                let root = package.as_document().root();
                normalize_xml_text(root);
                let xpath = Factory::new()
                    .build(path)
                    .map_err(err)?
                    .ok_or("Empty XPath")?;
                xpath
                    .evaluate(&Context::new(), root)
                    .map_err(err)?
                    .string()
            }
            "regex" => {
                let (input, pattern, group) = if a.len() >= 3 {
                    (first()?, a[1].as_str(), a[2].as_str())
                } else {
                    (
                        self.response,
                        first()?,
                        a.get(1).map_or("0", String::as_str),
                    )
                };
                let re = fancy_regex::Regex::new(pattern).map_err(err)?;
                let caps = re.captures(input).map_err(err)?;
                caps.as_ref()
                    .and_then(|c| {
                        if group.is_empty() {
                            c.get(0)
                        } else if let Ok(i) = group.parse::<usize>() {
                            c.get(i)
                        } else {
                            c.name(group)
                        }
                    })
                    .map_or("", |m| m.as_str())
                    .into()
            }
            _ => return Err(format!("Unknown custom uploader function: {name}")),
        })
    }
}
// Entity references and CDATA can create adjacent DOM text nodes. XPath treats
// each uninterrupted run of character data as one node, including in predicates.
fn normalize_xml_text(root: sxd_document::dom::Root<'_>) {
    let mut elements: Vec<_> = root.children().into_iter().filter_map(|c| c.element()).collect();
    while let Some(element) = elements.pop() {
        let mut children = element.children().into_iter().peekable();
        while let Some(child) = children.next() {
            if let Some(e) = child.element() {
                elements.push(e);
            } else if let Some(first) = child.text() {
                if children.peek().and_then(|c| c.text()).is_none() { continue; }
                let mut value = first.text().to_owned();
                while let Some(next) = children.next_if(|c| c.text().is_some()).and_then(|c| c.text()) {
                    value.push_str(next.text());
                    next.remove_from_parent();
                }
                first.set_text(&value);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn json_and_legacy() -> R<()> {
        let e = Env {
            response: r#"{"items":[{"url":"https://example.test/x"}]}"#,
            ..Default::default()
        };
        assert_eq!(e.render("{json:items[0].url}")?, "https://example.test/x");
        assert_eq!(
            e.render("$json:items[0].url$")?,
            e.render("{json:{response}|$.items[0]['url']}")?
        );
        Ok(())
    }
    #[test]
    fn xpath() -> R<()> {
        let e = Env {
            response: r#"<r><a n="1"/><a n="2">A&amp;B</a></r>"#,
            ..Default::default()
        };
        assert_eq!(e.render("{xml://a[@n='2']/text()}")?, "A&B");
        assert_eq!(e.render("{xml:{response}|/r/a[2]/@n}")?, "2");
        Ok(())
    }
    #[test]
    fn nested_regex_and_escape() -> R<()> {
        let e = Env {
            response: "item 42",
            input: "{response}",
            ..Default::default()
        };
        assert_eq!(
            e.render(r"{base64:{regex:{response}|item (?<id>\d+)|id}}")?,
            "NDI="
        );
        assert_eq!(
            e.render(r"\{x\} {input} {select:a\|b|c}")?,
            "{x} {response} a|b"
        );
        assert!(e.render("{base64:{input}").is_err());
        Ok(())
    }
}
