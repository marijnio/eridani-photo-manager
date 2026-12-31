use crate::models::{BatchMetadataPatch, PickFlag, XmpMetadata};
use anyhow::{Context, Result};
use regex::Regex;
use std::collections::HashSet;
use std::io::Write;
use std::path::Path;
use std::sync::OnceLock;
use uuid::Uuid;

fn decode_xml_entities(value: &str) -> String {
    value
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn encode_xml_entities(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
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

fn upsert_xmp_attr(open_tag: &str, name: &str, value: Option<&str>) -> String {
    let attr_re = Regex::new(&format!(r#"\s+{}\s*=\s*"[^"]*""#, regex::escape(name))).unwrap();
    let cleaned = attr_re.replace_all(open_tag, "").into_owned();
    let Some(val) = value else {
        return cleaned;
    };
    if let Some(pos) = cleaned.rfind("/>") {
        format!("{} {}=\"{}\"/>", cleaned[..pos].trim_end(), name, val)
    } else if let Some(pos) = cleaned.rfind('>') {
        format!("{} {}=\"{}\">", cleaned[..pos].trim_end(), name, val)
    } else {
        cleaned
    }
}

fn ensure_xmlns(open_tag: &str, prefix: &str, uri: &str) -> String {
    let attr_name = format!("xmlns:{}", prefix);
    if open_tag.contains(&attr_name) {
        open_tag.to_string()
    } else {
        upsert_xmp_attr(open_tag, &attr_name, Some(uri))
    }
}

fn build_minimal_xmp(rating: Option<i32>, pick_flag: PickFlag) -> String {
    let rating_val = rating.unwrap_or(0).clamp(0, 5);
    let pick_label = match pick_flag {
        PickFlag::Pick => "3",
        PickFlag::Reject => "1",
        PickFlag::None => "0",
    };
    let good_attr = match pick_flag {
        PickFlag::Pick => r#" xmpDM:good="true""#,
        PickFlag::Reject => r#" xmpDM:good="false""#,
        PickFlag::None => "",
    };
    format!(
        r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
   xmlns:xmp="http://ns.adobe.com/xap/1.0/"
   xmlns:digiKam="http://www.digikam.org/ns/1.0/"
   xmlns:xmpDM="http://ns.adobe.com/xmp/1.0/DynamicMedia/"
   xmp:Rating="{rating}"
   digiKam:PickLabel="{pick}"{good}/>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>
"#,
        rating = rating_val,
        pick = pick_label,
        good = good_attr
    )
}

/// Atomically updates or creates an `.xmp` sidecar with rating (`0..=5`) and/or pick flag.
/// Preserves existing tags such as `dc:subject`, `dc:title`, `dc:description`, and camera namespaces.
pub fn write_xmp_cull_metadata(
    path: &Path,
    rating: Option<i32>,
    pick_flag: Option<PickFlag>,
) -> Result<XmpMetadata> {
    write_xmp_cull_metadata_with_label(path, rating, pick_flag, None)
}

/// Atomically updates or creates an `.xmp` sidecar with rating (`0..=5`), pick flag, and/or color label.
/// Passing `label = Some("")` clears `xmp:Label`; `Some(val)` sets it; `None` preserves existing label.
pub fn write_xmp_cull_metadata_with_label(
    path: &Path,
    rating: Option<i32>,
    pick_flag: Option<PickFlag>,
    label: Option<&str>,
) -> Result<XmpMetadata> {
    let base_xml = if path.is_file() {
        let existing = std::fs::read_to_string(path).unwrap_or_default();
        if existing.contains("<rdf:Description") {
            existing
        } else {
            build_minimal_xmp(rating, pick_flag.unwrap_or(PickFlag::None))
        }
    } else {
        build_minimal_xmp(rating, pick_flag.unwrap_or(PickFlag::None))
    };

    static DESC_RE: OnceLock<Regex> = OnceLock::new();
    let desc_re = DESC_RE.get_or_init(|| Regex::new(r"(?is)<rdf:Description\b[^>]*>").unwrap());
    let next_xml = if let Some(m) = desc_re.find(&base_xml) {
        let mut tag = m.as_str().to_string();
        if let Some(r) = rating {
            let clamped = r.clamp(0, 5);
            tag = ensure_xmlns(&tag, "xmp", "http://ns.adobe.com/xap/1.0/");
            tag = upsert_xmp_attr(&tag, "xmp:Rating", Some(&clamped.to_string()));
            // Remove any child <xmp:Rating>...</xmp:Rating> element so attr is authoritative.
        }
        if let Some(flag) = pick_flag {
            tag = ensure_xmlns(&tag, "digiKam", "http://www.digikam.org/ns/1.0/");
            tag = ensure_xmlns(&tag, "xmpDM", "http://ns.adobe.com/xmp/1.0/DynamicMedia/");
            let (pick_label, good_opt) = match flag {
                PickFlag::Pick => ("3", Some("true")),
                PickFlag::Reject => ("1", Some("false")),
                PickFlag::None => ("0", None),
            };
            tag = upsert_xmp_attr(&tag, "digiKam:PickLabel", Some(pick_label));
            tag = upsert_xmp_attr(&tag, "xmpDM:good", good_opt);
            tag = upsert_xmp_attr(&tag, "crs:Pick", None);
        }
        if let Some(raw_label) = label {
            let trimmed = raw_label.trim();
            tag = ensure_xmlns(&tag, "xmp", "http://ns.adobe.com/xap/1.0/");
            let encoded = if trimmed.is_empty() {
                None
            } else {
                Some(encode_xml_entities(trimmed))
            };
            tag = upsert_xmp_attr(&tag, "xmp:Label", encoded.as_deref());
        }
        let mut updated = format!("{}{}{}", &base_xml[..m.start()], tag, &base_xml[m.end()..]);
        if rating.is_some() {
            static RATING_TAG_RE: OnceLock<Regex> = OnceLock::new();
            let r_re = RATING_TAG_RE
                .get_or_init(|| Regex::new(r"(?is)<xmp:Rating[^>]*>.*?</xmp:Rating>").unwrap());
            updated = r_re.replace_all(&updated, "").into_owned();
        }
        updated
    } else {
        base_xml
    };

    let parent = path.parent().context("XMP path has no parent directory")?;
    std::fs::create_dir_all(parent)?;
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("sidecar.xmp");
    let tmp_path = parent.join(format!("{}.tmp.{}", file_name, Uuid::new_v4()));
    {
        let mut f = std::fs::File::create(&tmp_path)?;
        f.write_all(next_xml.as_bytes())?;
        f.sync_all()?;
    }
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    Ok(parse_xmp_content(&next_xml))
}

fn replace_or_insert_child_block(xml: &str, tag_name: &str, block_opt: Option<&str>) -> String {
    let escaped = regex::escape(tag_name);
    let block_re = Regex::new(&format!(r"(?is)\s*<{}[^>]*>.*?</{}>", escaped, escaped)).unwrap();
    let self_close_re = Regex::new(&format!(r"(?is)\s*<{}[^>]*/>", escaped)).unwrap();
    let cleaned = block_re.replace_all(xml, "").into_owned();
    let cleaned = self_close_re.replace_all(&cleaned, "").into_owned();

    let Some(block) = block_opt else {
        return cleaned;
    };

    if let Some(pos) = cleaned.rfind("</rdf:Description>") {
        format!("{}\n   {}\n  {}", cleaned[..pos].trim_end(), block, &cleaned[pos..])
    } else {
        cleaned
    }
}

fn expand_self_closing_description(xml: &str) -> String {
    static SELF_DESC_RE: OnceLock<Regex> = OnceLock::new();
    let re = SELF_DESC_RE.get_or_init(|| Regex::new(r"(?is)<rdf:Description\b([^>]*)/>").unwrap());
    if let Some(cap) = re.captures(xml) {
        let m = cap.get(0).unwrap();
        let attrs = &cap[1];
        format!(
            "{}<rdf:Description{}>\n  </rdf:Description>{}",
            &xml[..m.start()],
            attrs,
            &xml[m.end()..]
        )
    } else {
        xml.to_string()
    }
}

fn atomic_write_xmp(path: &Path, content: &str) -> Result<XmpMetadata> {
    let parent = path.parent().context("XMP path has no parent directory")?;
    std::fs::create_dir_all(parent)?;
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("sidecar.xmp");
    let tmp_path = parent.join(format!("{}.tmp.{}", file_name, Uuid::new_v4()));
    {
        let mut f = std::fs::File::create(&tmp_path)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
    }
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    Ok(parse_xmp_content(content))
}

/// Atomically writes merged XMP metadata (rating, pick flag, label, keywords, title, caption)
/// into an `.xmp` sidecar while preserving existing camera/vendor namespaces and unrelated elements.
pub fn write_xmp_merged_metadata(path: &Path, merged: &XmpMetadata) -> Result<XmpMetadata> {
    let rating = merged.rating.map(|r| r.clamp(0, 5));
    let pick_flag = merged.pick_flag.unwrap_or(PickFlag::None);
    let label = merged
        .label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(encode_xml_entities);
    let title = merged
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(encode_xml_entities);
    let caption = merged
        .caption
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(encode_xml_entities);

    let mut seen = HashSet::new();
    let keywords: Vec<String> = merged
        .keywords
        .iter()
        .map(|k| k.trim())
        .filter(|k| !k.is_empty() && seen.insert((*k).to_string()))
        .map(encode_xml_entities)
        .collect();

    let needs_children = !keywords.is_empty() || title.is_some() || caption.is_some();

    let base_xml = if path.is_file() {
        let existing = std::fs::read_to_string(path).unwrap_or_default();
        if existing.contains("<rdf:Description") {
            existing
        } else {
            build_minimal_xmp(rating, pick_flag)
        }
    } else {
        build_minimal_xmp(rating, pick_flag)
    };

    let mut updated = if needs_children {
        expand_self_closing_description(&base_xml)
    } else {
        base_xml
    };

    static DESC_RE: OnceLock<Regex> = OnceLock::new();
    let desc_re = DESC_RE.get_or_init(|| Regex::new(r"(?is)<rdf:Description\b[^>]*>").unwrap());
    if let Some(m) = desc_re.find(&updated) {
        let mut tag = m.as_str().to_string();
        tag = ensure_xmlns(&tag, "xmp", "http://ns.adobe.com/xap/1.0/");
        tag = ensure_xmlns(&tag, "digiKam", "http://www.digikam.org/ns/1.0/");
        tag = ensure_xmlns(&tag, "xmpDM", "http://ns.adobe.com/xmp/1.0/DynamicMedia/");
        if needs_children {
            tag = ensure_xmlns(&tag, "dc", "http://purl.org/dc/elements/1.1/");
        }
        let rating_str = rating.map(|r| r.to_string());
        tag = upsert_xmp_attr(&tag, "xmp:Rating", rating_str.as_deref());
        let (pick_label, good_opt) = match pick_flag {
            PickFlag::Pick => ("3", Some("true")),
            PickFlag::Reject => ("1", Some("false")),
            PickFlag::None => ("0", None),
        };
        tag = upsert_xmp_attr(&tag, "digiKam:PickLabel", Some(pick_label));
        tag = upsert_xmp_attr(&tag, "xmpDM:good", good_opt);
        tag = upsert_xmp_attr(&tag, "crs:Pick", None);
        tag = upsert_xmp_attr(&tag, "xmp:Label", label.as_deref());
        updated = format!("{}{}{}", &updated[..m.start()], tag, &updated[m.end()..]);
    }

    static RATING_TAG_RE: OnceLock<Regex> = OnceLock::new();
    let r_re = RATING_TAG_RE
        .get_or_init(|| Regex::new(r"(?is)<xmp:Rating[^>]*>.*?</xmp:Rating>").unwrap());
    updated = r_re.replace_all(&updated, "").into_owned();

    let subject_block = if keywords.is_empty() {
        None
    } else {
        let items = keywords
            .iter()
            .map(|k| format!("     <rdf:li>{}</rdf:li>", k))
            .collect::<Vec<_>>()
            .join("\n");
        Some(format!(
            "<dc:subject>\n    <rdf:Bag>\n{}\n    </rdf:Bag>\n   </dc:subject>",
            items
        ))
    };
    updated = replace_or_insert_child_block(&updated, "dc:subject", subject_block.as_deref());

    let title_block = title.map(|t| {
        format!(
            "<dc:title>\n    <rdf:Alt>\n     <rdf:li xml:lang=\"x-default\">{}</rdf:li>\n    </rdf:Alt>\n   </dc:title>",
            t
        )
    });
    updated = replace_or_insert_child_block(&updated, "dc:title", title_block.as_deref());

    let desc_block = caption.map(|c| {
        format!(
            "<dc:description>\n    <rdf:Alt>\n     <rdf:li xml:lang=\"x-default\">{}</rdf:li>\n    </rdf:Alt>\n   </dc:description>",
            c
        )
    });
    updated = replace_or_insert_child_block(&updated, "dc:description", desc_block.as_deref());

    atomic_write_xmp(path, &updated)
}

/// Applies a partial batch metadata patch (rating, pick flag, label, title, caption,
/// add/remove keywords) to an `.xmp` sidecar while preserving unrelated fields and namespaces.
pub fn apply_xmp_metadata_patch(path: &Path, patch: &BatchMetadataPatch) -> Result<XmpMetadata> {
    let mut merged = if path.is_file() {
        read_xmp_file(path).unwrap_or_default()
    } else {
        XmpMetadata::default()
    };

    if let Some(r) = patch.rating {
        merged.rating = Some(r.clamp(0, 5));
    }
    if let Some(flag) = patch.pick_flag {
        merged.pick_flag = Some(flag);
    }
    if let Some(ref label) = patch.label {
        let trimmed = label.trim();
        merged.label = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }
    if let Some(ref title) = patch.title {
        let trimmed = title.trim();
        merged.title = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }
    if let Some(ref caption) = patch.caption {
        let trimmed = caption.trim();
        merged.caption = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }

    if !patch.remove_keywords.is_empty() {
        let remove_set: HashSet<String> = patch
            .remove_keywords
            .iter()
            .map(|k| k.trim().to_ascii_lowercase())
            .filter(|k| !k.is_empty())
            .collect();
        merged
            .keywords
            .retain(|k| !remove_set.contains(&k.trim().to_ascii_lowercase()));
    }

    if !patch.add_keywords.is_empty() {
        let mut seen: HashSet<String> = merged
            .keywords
            .iter()
            .map(|k| k.trim().to_ascii_lowercase())
            .collect();
        for raw in &patch.add_keywords {
            let trimmed = raw.trim();
            if !trimmed.is_empty() && seen.insert(trimmed.to_ascii_lowercase()) {
                merged.keywords.push(trimmed.to_string());
            }
        }
    }

    write_xmp_merged_metadata(path, &merged)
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

    #[test]
    fn writes_and_updates_xmp_preserving_keywords_and_title() {
        let tmp = tempfile::tempdir().unwrap();
        let xmp_path = tmp.path().join("IMG_001.xmp");

        // 1. Create new sidecar from scratch
        let created = write_xmp_cull_metadata(&xmp_path, Some(4), Some(PickFlag::Pick)).unwrap();
        assert_eq!(created.rating, Some(4));
        assert_eq!(created.pick_flag, Some(PickFlag::Pick));
        let reread = read_xmp_file(&xmp_path).unwrap();
        assert_eq!(reread.rating, Some(4));
        assert_eq!(reread.pick_flag, Some(PickFlag::Pick));

        // 2. Surgically update existing sidecar with keywords and title
        let rich = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmp:Rating="2" xmp:Label="Green">
   <dc:title><rdf:Alt><rdf:li xml:lang="x-default">Sunset Ridge</rdf:li></rdf:Alt></dc:title>
   <dc:subject><rdf:Bag><rdf:li>Alps</rdf:li><rdf:li>Autumn</rdf:li></rdf:Bag></dc:subject>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>"#;
        std::fs::write(&xmp_path, rich).unwrap();

        let updated = write_xmp_cull_metadata(&xmp_path, Some(5), Some(PickFlag::Reject)).unwrap();
        assert_eq!(updated.rating, Some(5));
        assert_eq!(updated.pick_flag, Some(PickFlag::Reject));
        assert_eq!(updated.label.as_deref(), Some("Green"));
        assert_eq!(updated.title.as_deref(), Some("Sunset Ridge"));
        assert_eq!(updated.keywords, vec!["Alps", "Autumn"]);

        // 3. Clear rating to 0 and flag to None
        let cleared = write_xmp_cull_metadata(&xmp_path, Some(0), Some(PickFlag::None)).unwrap();
        assert_eq!(cleared.rating, Some(0));
        assert_eq!(cleared.pick_flag, Some(PickFlag::None));
        assert_eq!(cleared.keywords, vec!["Alps", "Autumn"]);
    }

    #[test]
    fn writes_merged_xmp_metadata_roundtrip_and_escapes_entities() {
        let tmp = tempfile::tempdir().unwrap();
        let xmp_path = tmp.path().join("MERGE_001.xmp");

        let merged = XmpMetadata {
            rating: Some(5),
            label: Some("Yellow".to_string()),
            pick_flag: Some(PickFlag::Pick),
            keywords: vec![
                "Dolomites".to_string(),
                "Sunrise & Fog".to_string(),
                "Dolomites".to_string(),
            ],
            title: Some("Tre Cime <Dawn>".to_string()),
            caption: Some("Shot \"wide\" at 06:10".to_string()),
        };

        let written = write_xmp_merged_metadata(&xmp_path, &merged).unwrap();
        assert_eq!(written.rating, Some(5));
        assert_eq!(written.label.as_deref(), Some("Yellow"));
        assert_eq!(written.pick_flag, Some(PickFlag::Pick));
        assert_eq!(written.keywords, vec!["Dolomites", "Sunrise & Fog"]);
        assert_eq!(written.title.as_deref(), Some("Tre Cime <Dawn>"));
        assert_eq!(written.caption.as_deref(), Some("Shot \"wide\" at 06:10"));

        // Preserves custom namespace when updating again
        let raw = std::fs::read_to_string(&xmp_path).unwrap();
        let with_custom = raw.replace(
            "xmlns:xmp=",
            "xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\" crs:Version=\"15.0\" xmlns:xmp=",
        );
        std::fs::write(&xmp_path, with_custom).unwrap();

        let merged2 = XmpMetadata {
            rating: Some(4),
            label: None,
            pick_flag: Some(PickFlag::None),
            keywords: vec!["Alps".to_string()],
            title: None,
            caption: None,
        };
        let reread = write_xmp_merged_metadata(&xmp_path, &merged2).unwrap();
        assert_eq!(reread.rating, Some(4));
        assert_eq!(reread.label, None);
        assert_eq!(reread.pick_flag, Some(PickFlag::None));
        assert_eq!(reread.keywords, vec!["Alps"]);
        assert_eq!(reread.title, None);
        let raw2 = std::fs::read_to_string(&xmp_path).unwrap();
        assert!(raw2.contains("crs:Version=\"15.0\""));
    }

    #[test]
    fn applies_batch_metadata_patch_preserving_existing_fields() {
        let tmp = tempfile::tempdir().unwrap();
        let xmp_path = tmp.path().join("BATCH_001.xmp");

        let initial = XmpMetadata {
            rating: Some(3),
            label: Some("Blue".to_string()),
            pick_flag: Some(PickFlag::None),
            keywords: vec!["Travel".to_string(), "OldTag".to_string()],
            title: Some("Original Title".to_string()),
            caption: Some("Original Caption".to_string()),
        };
        write_xmp_merged_metadata(&xmp_path, &initial).unwrap();

        let patch = BatchMetadataPatch {
            photo_ids: vec!["BATCH_001".to_string()],
            rating: Some(5),
            pick_flag: Some(PickFlag::Pick),
            label: None,
            add_keywords: vec!["Alps".to_string(), "travel".to_string(), "Summer".to_string()],
            remove_keywords: vec!["oldtag".to_string()],
            title: None,
            caption: Some("".to_string()),
        };
        let updated = apply_xmp_metadata_patch(&xmp_path, &patch).unwrap();
        assert_eq!(updated.rating, Some(5));
        assert_eq!(updated.pick_flag, Some(PickFlag::Pick));
        assert_eq!(updated.label.as_deref(), Some("Blue"));
        assert_eq!(updated.title.as_deref(), Some("Original Title"));
        assert_eq!(updated.caption, None);
        assert_eq!(updated.keywords, vec!["Travel", "Alps", "Summer"]);
    }
}
