use crate::models::{PickFlag, XmpMetadata};
use regex::Regex;
use std::collections::HashSet;
use std::path::Path;
use std::sync::OnceLock;

fn decode_xml_entities(value: &str) -> String {
    value
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn extract_attr_or_tag(xml: &str, name: &str) -> Option<String> {
    let escaped = regex::escape(name);
    let attr_re = Regex::new(&format!(r#"(?i){}\s*=\s*"([^"]*)""#, escaped)).ok()?;
    if let Some(cap) = attr_re.captures(xml) {
        return Some(decode_xml_entities(cap[1].trim()));
    }
    let tag_re = Regex::new(&format!(r"(?i)<{}[^>]*>([^<]+)</{}>", escaped, escaped)).ok()?;
    if let Some(cap) = tag_re.captures(xml) {
        return Some(decode_xml_entities(cap[1].trim()));
    }
    None
}

fn extract_bag_items(xml: &str, parent_tag: &str) -> Vec<String> {
    static LI_RE: OnceLock<Regex> = OnceLock::new();
    let li_re = LI_RE.get_or_init(|| Regex::new(r"(?i)<rdf:li[^>]*>([^<]+)</rdf:li>").unwrap());
    let escaped = regex::escape(parent_tag);
    let Ok(block_re) = Regex::new(&format!(
        r"(?is)<{}[^>]*>(.*?)</{}>",
        escaped, escaped
    )) else {
        return Vec::new();
    };
    let Some(cap) = block_re.captures(xml) else {
        return Vec::new();
    };
    li_re
        .captures_iter(&cap[1])
        .filter_map(|m| {
            let v = decode_xml_entities(m[1].trim());
            if v.is_empty() { None } else { Some(v) }
        })
        .collect()
}

pub fn parse_xmp_content(xml: &str) -> XmpMetadata {
    let mut rating: Option<i32> = None;
    let mut pick_flag = PickFlag::None;

    if let Some(raw) = extract_attr_or_tag(xml, "xmp:Rating") {
        if let Ok(parsed) = raw.parse::<i32>() {
            if parsed == -1 {
                pick_flag = PickFlag::Reject;
            } else if (0..=5).contains(&parsed) {
                rating = Some(parsed);
            }
        }
    }

    if let Some(dk) = extract_attr_or_tag(xml, "digiKam:PickLabel") {
        if dk == "3" {
            pick_flag = PickFlag::Pick;
        } else if dk == "1" {
            pick_flag = PickFlag::Reject;
        }
    }

    if let Some(crs) =
        extract_attr_or_tag(xml, "xmpDM:good").or_else(|| extract_attr_or_tag(xml, "crs:Pick"))
    {
        if crs == "true" || crs == "1" {
            pick_flag = PickFlag::Pick;
        } else if crs == "false" || crs == "-1" {
            pick_flag = PickFlag::Reject;
        }
    }

    let label = extract_attr_or_tag(xml, "xmp:Label").filter(|s| !s.is_empty());

    let mut seen = HashSet::new();
    let mut keywords = Vec::new();
    for kw in extract_bag_items(xml, "dc:subject")
        .into_iter()
        .chain(extract_bag_items(xml, "lr:hierarchicalSubject"))
    {
        if seen.insert(kw.clone()) {
            keywords.push(kw);
        }
    }

    let title = extract_bag_items(xml, "dc:title").into_iter().next();
    let caption = extract_bag_items(xml, "dc:description").into_iter().next();

    XmpMetadata {
        rating,
        label,
        pick_flag: Some(pick_flag),
        keywords,
        title,
        caption,
    }
}

pub fn read_xmp_file(path: &Path) -> Option<XmpMetadata> {
    let content = std::fs::read_to_string(path).ok()?;
    Some(parse_xmp_content(&content))
}

fn normalize_string_list(value: Option<&serde_json::Value>) -> Vec<String> {
    let Some(arr) = value.and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in arr {
        if let Some(s) = item.as_str() {
            let trimmed = s.trim();
            if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
                out.push(trimmed.to_string());
            }
        }
    }
    out
}

pub fn parse_rrdata_metadata(raw: &str) -> Option<XmpMetadata> {
    let parsed: serde_json::Value = serde_json::from_str(raw).ok()?;
    let obj = parsed.as_object()?;

    let mut rating: Option<i32> = None;
    let mut pick_flag = PickFlag::None;

    if let Some(num) = obj.get("rating").and_then(|v| v.as_i64()) {
        if num == -1 {
            pick_flag = PickFlag::Reject;
        } else if (0..=5).contains(&num) {
            rating = Some(num as i32);
        }
    }

    if let Some(flag_val) = obj.get("pickFlag").or_else(|| obj.get("flag")) {
        match flag_val {
            serde_json::Value::String(s) if s == "pick" => pick_flag = PickFlag::Pick,
            serde_json::Value::String(s) if s == "reject" => pick_flag = PickFlag::Reject,
            serde_json::Value::Number(n) if n.as_i64() == Some(1) => pick_flag = PickFlag::Pick,
            serde_json::Value::Number(n) if n.as_i64() == Some(-1) => pick_flag = PickFlag::Reject,
            serde_json::Value::Bool(true) => pick_flag = PickFlag::Pick,
            serde_json::Value::Bool(false) => pick_flag = PickFlag::Reject,
            _ => {}
        }
    }

    let label = obj
        .get("label")
        .or_else(|| obj.get("colorLabel"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let keywords = normalize_string_list(obj.get("tags").or_else(|| obj.get("keywords")));

    let title = obj
        .get("title")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let caption = obj
        .get("caption")
        .or_else(|| obj.get("description"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    if rating.is_none()
        && label.is_none()
        && pick_flag == PickFlag::None
        && keywords.is_empty()
        && title.is_none()
        && caption.is_none()
    {
        return None;
    }

    Some(XmpMetadata {
        rating,
        label,
        pick_flag: Some(pick_flag),
        keywords,
        title,
        caption,
    })
}

pub fn read_rrdata_metadata(path: &Path) -> Option<XmpMetadata> {
    let content = std::fs::read_to_string(path).ok()?;
    parse_rrdata_metadata(&content)
}

pub fn merge_sidecar_metadata(
    xmp: Option<XmpMetadata>,
    rrdata: Option<XmpMetadata>,
    prefer_rrdata: bool,
) -> Option<XmpMetadata> {
    let (primary, secondary) = match (xmp, rrdata) {
        (None, None) => return None,
        (Some(x), None) => return Some(x),
        (None, Some(r)) => return Some(r),
        (Some(x), Some(r)) => {
            if prefer_rrdata {
                (r, x)
            } else {
                (x, r)
            }
        }
    };

    let primary_flag = primary.pick_flag.unwrap_or(PickFlag::None);
    let pick_flag = if primary_flag != PickFlag::None {
        primary_flag
    } else {
        secondary.pick_flag.unwrap_or(PickFlag::None)
    };

    let rating = match (primary.rating, secondary.rating) {
        (Some(r), _) if r > 0 => Some(r),
        (pr, sr) => sr.or(pr),
    };

    let mut seen = HashSet::new();
    let mut keywords = Vec::new();
    for kw in primary
        .keywords
        .into_iter()
        .chain(secondary.keywords)
    {
        if seen.insert(kw.clone()) {
            keywords.push(kw);
        }
    }

    Some(XmpMetadata {
        rating,
        label: primary.label.or(secondary.label),
        pick_flag: Some(pick_flag),
        keywords,
        title: primary.title.or(secondary.title),
        caption: primary.caption.or(secondary.caption),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rapidraw_and_lightroom_xmp() {
        let pick_xml = r#"<rdf:Description xmp:Rating="5" xmp:Label="Yellow" digiKam:PickLabel="3">
          <dc:subject><rdf:Bag><rdf:li>Alps</rdf:li><rdf:li>Tschengla</rdf:li></rdf:Bag></dc:subject>
        </rdf:Description>"#;
        let meta = parse_xmp_content(pick_xml);
        assert_eq!(meta.rating, Some(5));
        assert_eq!(meta.label.as_deref(), Some("Yellow"));
        assert_eq!(meta.pick_flag, Some(PickFlag::Pick));
        assert_eq!(meta.keywords, vec!["Alps", "Tschengla"]);

        let reject_xml = r#"<rdf:Description xmp:Rating="-1" />"#;
        let rej = parse_xmp_content(reject_xml);
        assert_eq!(rej.rating, None);
        assert_eq!(rej.pick_flag, Some(PickFlag::Reject));
    }

    #[test]
    fn parses_rrdata_metadata_and_merges_with_xmp() {
        let meta = parse_rrdata_metadata(
            r#"{"version":1,"rating":4,"tags":null,"adjustments":{}}"#,
        )
        .unwrap();
        assert_eq!(meta.rating, Some(4));
        assert_eq!(meta.pick_flag, Some(PickFlag::None));
        assert!(meta.keywords.is_empty());

        let rejected =
            parse_rrdata_metadata(r#"{"version":1,"rating":-1,"tags":["Discard"]}"#).unwrap();
        assert_eq!(rejected.rating, None);
        assert_eq!(rejected.pick_flag, Some(PickFlag::Reject));
        assert_eq!(rejected.keywords, vec!["Discard"]);

        assert!(parse_rrdata_metadata("not json").is_none());
        assert!(parse_rrdata_metadata(r#"{"version":1,"tags":null}"#).is_none());

        let merged = merge_sidecar_metadata(
            Some(XmpMetadata {
                rating: Some(3),
                pick_flag: Some(PickFlag::Pick),
                keywords: vec!["Family".to_string()],
                ..Default::default()
            }),
            Some(XmpMetadata {
                rating: Some(4),
                pick_flag: Some(PickFlag::None),
                keywords: vec!["Christmas".to_string()],
                ..Default::default()
            }),
            true,
        )
        .unwrap();
        assert_eq!(merged.rating, Some(4));
        assert_eq!(merged.pick_flag, Some(PickFlag::Pick));
        assert_eq!(merged.keywords, vec!["Christmas", "Family"]);
    }
}
