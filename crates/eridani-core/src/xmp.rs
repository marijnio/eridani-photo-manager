use crate::models::{BatchMetadataPatch, PickFlag, SidecarSyncMode, XmpMetadata};
use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Utc};
use regex::Regex;
use std::collections::HashSet;
use std::io::{Read, Write};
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
    let creator = extract_bag_items(xml, "dc:creator")
        .into_iter()
        .next()
        .or_else(|| extract_attr_or_tag(xml, "dc:creator").filter(|s| !s.is_empty()));
    let copyright = extract_bag_items(xml, "dc:rights")
        .into_iter()
        .next()
        .or_else(|| extract_attr_or_tag(xml, "dc:rights").filter(|s| !s.is_empty()));
    let usage_terms = extract_bag_items(xml, "xmpRights:UsageTerms")
        .into_iter()
        .next()
        .or_else(|| extract_attr_or_tag(xml, "xmpRights:UsageTerms").filter(|s| !s.is_empty()));
    let date_created = extract_attr_or_tag(xml, "xmp:CreateDate")
        .or_else(|| extract_attr_or_tag(xml, "photoshop:DateCreated"))
        .filter(|s| !s.is_empty());

    XmpMetadata {
        rating,
        label,
        pick_flag: Some(pick_flag),
        keywords,
        title,
        caption,
        creator,
        copyright,
        usage_terms,
        date_created,
    }
}

pub fn read_xmp_file(path: &Path) -> Option<XmpMetadata> {
    let content = std::fs::read_to_string(path).ok()?;
    Some(parse_xmp_content(&content))
}

fn has_any_xmp_metadata(meta: &XmpMetadata) -> bool {
    meta.rating.is_some()
        || meta.label.is_some()
        || matches!(meta.pick_flag, Some(PickFlag::Pick) | Some(PickFlag::Reject))
        || !meta.keywords.is_empty()
        || meta.title.is_some()
        || meta.caption.is_some()
        || meta.creator.is_some()
        || meta.copyright.is_some()
        || meta.usage_terms.is_some()
        || meta.date_created.is_some()
}

fn find_xmp_packet_in_bytes(buf: &[u8]) -> Option<String> {
    let start_markers: &[&[u8]] = &[b"<x:xmpmeta", b"<xmpmeta", b"<rdf:RDF"];
    let end_markers: &[&[u8]] = &[b"</x:xmpmeta>", b"</xmpmeta>", b"</rdf:RDF>"];
    for (sm, em) in start_markers.iter().zip(end_markers.iter()) {
        if let Some(s) = buf.windows(sm.len()).position(|w| w == *sm) {
            let tail = &buf[s..];
            if let Some(e) = tail.windows(em.len()).position(|w| w == *em) {
                let slice = &tail[..e + em.len()];
                if let Ok(xml) = std::str::from_utf8(slice) {
                    return Some(xml.to_string());
                }
                return Some(String::from_utf8_lossy(slice).into_owned());
            }
        }
    }
    None
}

/// Extracts raw embedded `<x:xmpmeta>...</x:xmpmeta>` XML packet strictly read-only
/// from JPEG (`APP1`), PNG (`iTXt`), WebP (`XMP `), Canon `.CR3` (`uuid`), or TIFF/DNG/RAW headers.
pub fn extract_embedded_xmp_xml(path: &Path) -> Option<String> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if ext == "cr3" {
        if let Some(bytes) = crate::dng_preview::extract_cr3_xmp_bytes(path) {
            if let Some(xml) = find_xmp_packet_in_bytes(&bytes) {
                return Some(xml);
            }
        }
    }

    const MAX_HEADER_BYTES: u64 = 512 * 1024;
    let file = std::fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_HEADER_BYTES).read_to_end(&mut buf).ok()?;
    if buf.is_empty() {
        return None;
    }

    // JPEG APP1 XMP segment fast path
    if buf.len() >= 4 && buf[0] == 0xff && buf[1] == 0xd8 {
        const XMP_HDR: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
        let mut i = 2usize;
        while i + 4 <= buf.len() {
            if buf[i] != 0xff {
                break;
            }
            let marker = buf[i + 1];
            i += 2;
            if marker == 0xda || marker == 0xd9 {
                break;
            }
            if marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
                continue;
            }
            if i + 2 > buf.len() {
                break;
            }
            let seg_len = u16::from_be_bytes([buf[i], buf[i + 1]]) as usize;
            if seg_len < 2 || i + seg_len > buf.len() {
                break;
            }
            if marker == 0xe1 && seg_len > 2 + XMP_HDR.len() {
                let payload = &buf[i + 2..i + seg_len];
                if payload.starts_with(XMP_HDR) {
                    let xml_bytes = &payload[XMP_HDR.len()..];
                    if let Some(xml) = find_xmp_packet_in_bytes(xml_bytes) {
                        return Some(xml);
                    }
                }
            }
            i += seg_len;
        }
    }

    // PNG iTXt XML:com.adobe.xmp chunk fast path
    if buf.len() >= 8 && &buf[0..8] == b"\x89PNG\r\n\x1a\n" {
        const PNG_XMP_KEY: &[u8] = b"XML:com.adobe.xmp\0";
        let mut pos = 8usize;
        while pos + 8 <= buf.len() {
            let chunk_len =
                u32::from_be_bytes([buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]]) as usize;
            let ctype = &buf[pos + 4..pos + 8];
            let data_start = pos + 8;
            let Some(data_end) = data_start.checked_add(chunk_len) else {
                break;
            };
            if data_end > buf.len() {
                break;
            }
            if ctype == b"iTXt" {
                let payload = &buf[data_start..data_end];
                if payload.starts_with(PNG_XMP_KEY) {
                    if let Some(xml) = find_xmp_packet_in_bytes(&payload[PNG_XMP_KEY.len()..]) {
                        return Some(xml);
                    }
                }
            }
            if ctype == b"IDAT" || ctype == b"IEND" {
                break;
            }
            pos = data_end.saturating_add(4);
        }
    }

    // WebP RIFF `XMP ` chunk fast path
    if buf.len() >= 12 && &buf[0..4] == b"RIFF" && &buf[8..12] == b"WEBP" {
        let mut pos = 12usize;
        while pos + 8 <= buf.len() {
            let ctype = &buf[pos..pos + 4];
            let clen =
                u32::from_le_bytes([buf[pos + 4], buf[pos + 5], buf[pos + 6], buf[pos + 7]]) as usize;
            let data_start = pos + 8;
            let Some(data_end) = data_start.checked_add(clen) else {
                break;
            };
            if data_end > buf.len() {
                break;
            }
            if ctype == b"XMP " {
                if let Some(xml) = find_xmp_packet_in_bytes(&buf[data_start..data_end]) {
                    return Some(xml);
                }
            }
            pos = data_end + (clen & 1);
        }
    }

    // Bounded header scan fallback for TIFF/DNG/RAW/other containers
    find_xmp_packet_in_bytes(&buf)
}

/// Reads embedded XMP metadata strictly read-only without modifying the source file.
pub fn read_embedded_xmp_metadata(path: &Path) -> Option<XmpMetadata> {
    let xml = extract_embedded_xmp_xml(path)?;
    let meta = parse_xmp_content(&xml);
    has_any_xmp_metadata(&meta).then_some(meta)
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

    let opt_str = |keys: &[&str]| {
        keys.iter().find_map(|k| {
            obj.get(*k)
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
    };

    let label = opt_str(&["label", "colorLabel"]);
    let keywords = normalize_string_list(obj.get("tags").or_else(|| obj.get("keywords")));
    let title = opt_str(&["title"]);
    let caption = opt_str(&["caption", "description"]);
    let creator = opt_str(&["creator", "artist"]);
    let copyright = opt_str(&["copyright"]);
    let usage_terms = opt_str(&["usageTerms", "usage_terms"]);
    let date_created = opt_str(&["dateCreated", "date_created"]);

    let meta = XmpMetadata {
        rating,
        label,
        pick_flag: Some(pick_flag),
        keywords,
        title,
        caption,
        creator,
        copyright,
        usage_terms,
        date_created,
    };

    has_any_xmp_metadata(&meta).then_some(meta)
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
        creator: primary.creator.or(secondary.creator),
        copyright: primary.copyright.or(secondary.copyright),
        usage_terms: primary.usage_terms.or(secondary.usage_terms),
        date_created: primary.date_created.or(secondary.date_created),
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

/// Atomically writes merged XMP metadata (rating, pick flag, label, keywords, title, caption,
/// creator, copyright, usage terms, and date created) into an `.xmp` sidecar while preserving
/// existing camera/vendor namespaces and unrelated elements.
pub fn write_xmp_merged_metadata(path: &Path, merged: &XmpMetadata) -> Result<XmpMetadata> {
    let rating = merged.rating.map(|r| r.clamp(0, 5));
    let pick_flag = merged.pick_flag.unwrap_or(PickFlag::None);
    let clean_enc = |v: Option<&str>| {
        v.map(str::trim)
            .filter(|s| !s.is_empty())
            .map(encode_xml_entities)
    };
    let label = clean_enc(merged.label.as_deref());
    let title = clean_enc(merged.title.as_deref());
    let caption = clean_enc(merged.caption.as_deref());
    let creator = clean_enc(merged.creator.as_deref());
    let copyright = clean_enc(merged.copyright.as_deref());
    let usage_terms = clean_enc(merged.usage_terms.as_deref());
    let date_created = clean_enc(merged.date_created.as_deref());

    let mut seen = HashSet::new();
    let keywords: Vec<String> = merged
        .keywords
        .iter()
        .map(|k| k.trim())
        .filter(|k| !k.is_empty() && seen.insert((*k).to_string()))
        .map(encode_xml_entities)
        .collect();

    let needs_dc = !keywords.is_empty()
        || title.is_some()
        || caption.is_some()
        || creator.is_some()
        || copyright.is_some();
    let needs_rights = usage_terms.is_some();
    let needs_children = needs_dc || needs_rights;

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
        if needs_dc {
            tag = ensure_xmlns(&tag, "dc", "http://purl.org/dc/elements/1.1/");
        }
        if needs_rights {
            tag = ensure_xmlns(&tag, "xmpRights", "http://ns.adobe.com/xap/1.0/rights/");
        }
        if date_created.is_some() {
            tag = ensure_xmlns(&tag, "photoshop", "http://ns.adobe.com/photoshop/1.0/");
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
        tag = upsert_xmp_attr(&tag, "xmp:CreateDate", date_created.as_deref());
        tag = upsert_xmp_attr(&tag, "photoshop:DateCreated", date_created.as_deref());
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

    let creator_block = creator.map(|cr| {
        format!(
            "<dc:creator>\n    <rdf:Seq>\n     <rdf:li>{}</rdf:li>\n    </rdf:Seq>\n   </dc:creator>",
            cr
        )
    });
    updated = replace_or_insert_child_block(&updated, "dc:creator", creator_block.as_deref());

    let rights_block = copyright.map(|cp| {
        format!(
            "<dc:rights>\n    <rdf:Alt>\n     <rdf:li xml:lang=\"x-default\">{}</rdf:li>\n    </rdf:Alt>\n   </dc:rights>",
            cp
        )
    });
    updated = replace_or_insert_child_block(&updated, "dc:rights", rights_block.as_deref());

    let usage_block = usage_terms.map(|u| {
        format!(
            "<xmpRights:UsageTerms>\n    <rdf:Alt>\n     <rdf:li xml:lang=\"x-default\">{}</rdf:li>\n    </rdf:Alt>\n   </xmpRights:UsageTerms>",
            u
        )
    });
    updated =
        replace_or_insert_child_block(&updated, "xmpRights:UsageTerms", usage_block.as_deref());

    atomic_write_xmp(path, &updated)
}

/// Atomically updates ONLY metadata keys inside a RapidRAW `.rrdata` JSON sidecar,
/// preserving `adjustments`, `masks`, `crop`, `history`, and all other editor keys verbatim.
pub fn write_rrdata_metadata_sync(path: &Path, meta: &XmpMetadata) -> Result<()> {
    let mut root: serde_json::Value = if path.is_file() {
        let raw = std::fs::read_to_string(path).unwrap_or_default();
        serde_json::from_str(&raw).unwrap_or_else(|_| serde_json::json!({ "version": 1 }))
    } else {
        serde_json::json!({ "version": 1 })
    };
    if !root.is_object() {
        root = serde_json::json!({ "version": 1 });
    }
    let obj = root.as_object_mut().unwrap();

    let pick_flag = meta.pick_flag.unwrap_or(PickFlag::None);
    if pick_flag == PickFlag::Reject {
        obj.insert("rating".to_string(), serde_json::json!(-1));
        obj.insert("pickFlag".to_string(), serde_json::json!("reject"));
    } else {
        if let Some(r) = meta.rating {
            obj.insert("rating".to_string(), serde_json::json!(r.clamp(0, 5)));
        } else {
            obj.remove("rating");
        }
        match pick_flag {
            PickFlag::Pick => {
                obj.insert("pickFlag".to_string(), serde_json::json!("pick"));
            }
            PickFlag::None => {
                obj.remove("pickFlag");
            }
            PickFlag::Reject => {}
        }
    }

    let set_opt_str = |obj: &mut serde_json::Map<String, serde_json::Value>, key: &str, val: &Option<String>| {
        if let Some(s) = val.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            obj.insert(key.to_string(), serde_json::json!(s));
        } else {
            obj.remove(key);
        }
    };

    set_opt_str(obj, "label", &meta.label);
    if meta.keywords.is_empty() {
        obj.insert("tags".to_string(), serde_json::json!([]));
    } else {
        obj.insert("tags".to_string(), serde_json::json!(meta.keywords));
    }
    set_opt_str(obj, "title", &meta.title);
    set_opt_str(obj, "caption", &meta.caption);
    set_opt_str(obj, "creator", &meta.creator);
    set_opt_str(obj, "copyright", &meta.copyright);
    set_opt_str(obj, "usageTerms", &meta.usage_terms);
    set_opt_str(obj, "dateCreated", &meta.date_created);

    let parent = path.parent().context("rrdata path has no parent directory")?;
    std::fs::create_dir_all(parent)?;
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("sidecar.rrdata");
    let tmp_path = parent.join(format!("{}.tmp.{}", file_name, Uuid::new_v4()));
    let json = serde_json::to_string_pretty(&root)? + "\n";
    {
        let mut f = std::fs::File::create(&tmp_path)?;
        f.write_all(json.as_bytes())?;
        f.sync_all()?;
    }
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    Ok(())
}

/// Writes photo metadata according to the configured `SidecarSyncMode`.
pub fn write_photo_sidecar_metadata(
    xmp_path: &Path,
    rrdata_path: Option<&Path>,
    mode: SidecarSyncMode,
    merged: &XmpMetadata,
) -> Result<XmpMetadata> {
    match mode {
        SidecarSyncMode::StandardXmp => write_xmp_merged_metadata(xmp_path, merged),
        SidecarSyncMode::DualSync => {
            let written = write_xmp_merged_metadata(xmp_path, merged)?;
            if let Some(rr) = rrdata_path {
                write_rrdata_metadata_sync(rr, &written)?;
            }
            Ok(written)
        }
        SidecarSyncMode::RapidRawNative => {
            if let Some(rr) = rrdata_path {
                write_rrdata_metadata_sync(rr, merged)?;
                if xmp_path.is_file() {
                    return write_xmp_merged_metadata(xmp_path, merged);
                }
                return Ok(merged.clone());
            }
            write_xmp_merged_metadata(xmp_path, merged)
        }
    }
}

fn shift_iso_datetime(base_iso: &str, delta_seconds: i64) -> Option<String> {
    let dt = DateTime::parse_from_rfc3339(base_iso.trim())
        .ok()
        .map(|d| d.with_timezone(&Utc))?;
    let shifted = dt + Duration::seconds(delta_seconds);
    Some(shifted.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

/// Computes the next merged metadata from an existing `XmpMetadata` plus a `BatchMetadataPatch`,
/// handling `date_created` overrides and `date_shift_seconds` deltas cleanly.
pub fn compute_patched_metadata(
    mut merged: XmpMetadata,
    patch: &BatchMetadataPatch,
    current_captured_at: Option<&str>,
) -> XmpMetadata {
    if let Some(r) = patch.rating {
        merged.rating = Some(r.clamp(0, 5));
    }
    if let Some(flag) = patch.pick_flag {
        merged.pick_flag = Some(flag);
    }
    let apply_opt = |target: &mut Option<String>, val: &Option<String>| {
        if let Some(ref s) = val {
            let trimmed = s.trim();
            *target = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
    };
    apply_opt(&mut merged.label, &patch.label);
    apply_opt(&mut merged.title, &patch.title);
    apply_opt(&mut merged.caption, &patch.caption);
    apply_opt(&mut merged.creator, &patch.creator);
    apply_opt(&mut merged.copyright, &patch.copyright);
    apply_opt(&mut merged.usage_terms, &patch.usage_terms);
    apply_opt(&mut merged.date_created, &patch.date_created);

    if let Some(delta_secs) = patch.date_shift_seconds {
        if delta_secs != 0 {
            let base = merged.date_created.as_deref().or(current_captured_at);
            if let Some(b) = base {
                if let Some(shifted) = shift_iso_datetime(b, delta_secs) {
                    merged.date_created = Some(shifted);
                }
            }
        }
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

    merged
}

/// Applies a partial batch metadata patch (rating, pick flag, label, title, caption,
/// editorial/rights, date override/shift, add/remove keywords) to an `.xmp` sidecar while
/// preserving unrelated fields and namespaces.
pub fn apply_xmp_metadata_patch(path: &Path, patch: &BatchMetadataPatch) -> Result<XmpMetadata> {
    let base = if path.is_file() {
        read_xmp_file(path).unwrap_or_default()
    } else {
        XmpMetadata::default()
    };
    let merged = compute_patched_metadata(base, patch, None);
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

        let created = write_xmp_cull_metadata(&xmp_path, Some(4), Some(PickFlag::Pick)).unwrap();
        assert_eq!(created.rating, Some(4));
        assert_eq!(created.pick_flag, Some(PickFlag::Pick));
        let reread = read_xmp_file(&xmp_path).unwrap();
        assert_eq!(reread.rating, Some(4));
        assert_eq!(reread.pick_flag, Some(PickFlag::Pick));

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
            creator: Some("Alex Rivera".to_string()),
            copyright: Some("(c) 2026 Alex Rivera".to_string()),
            usage_terms: Some("Editorial Only".to_string()),
            date_created: Some("2026-07-14T06:10:00Z".to_string()),
        };

        let written = write_xmp_merged_metadata(&xmp_path, &merged).unwrap();
        assert_eq!(written.rating, Some(5));
        assert_eq!(written.label.as_deref(), Some("Yellow"));
        assert_eq!(written.pick_flag, Some(PickFlag::Pick));
        assert_eq!(written.keywords, vec!["Dolomites", "Sunrise & Fog"]);
        assert_eq!(written.title.as_deref(), Some("Tre Cime <Dawn>"));
        assert_eq!(written.caption.as_deref(), Some("Shot \"wide\" at 06:10"));
        assert_eq!(written.creator.as_deref(), Some("Alex Rivera"));
        assert_eq!(written.copyright.as_deref(), Some("(c) 2026 Alex Rivera"));
        assert_eq!(written.usage_terms.as_deref(), Some("Editorial Only"));
        assert_eq!(written.date_created.as_deref(), Some("2026-07-14T06:10:00Z"));

        let raw = std::fs::read_to_string(&xmp_path).unwrap();
        let with_custom = raw.replace(
            "xmlns:xmp=",
            "xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\" crs:Version=\"15.0\" xmlns:xmp=",
        );
        std::fs::write(&xmp_path, with_custom).unwrap();

        let merged2 = XmpMetadata {
            rating: Some(4),
            pick_flag: Some(PickFlag::None),
            keywords: vec!["Alps".to_string()],
            ..Default::default()
        };
        let reread = write_xmp_merged_metadata(&xmp_path, &merged2).unwrap();
        assert_eq!(reread.rating, Some(4));
        assert_eq!(reread.label, None);
        assert_eq!(reread.pick_flag, Some(PickFlag::None));
        assert_eq!(reread.keywords, vec!["Alps"]);
        assert_eq!(reread.title, None);
        assert_eq!(reread.creator, None);
        let raw2 = std::fs::read_to_string(&xmp_path).unwrap();
        assert!(raw2.contains("crs:Version=\"15.0\""));
    }

    #[test]
    fn applies_batch_metadata_patch_and_date_shift() {
        let tmp = tempfile::tempdir().unwrap();
        let xmp_path = tmp.path().join("BATCH_001.xmp");

        let initial = XmpMetadata {
            rating: Some(3),
            label: Some("Blue".to_string()),
            pick_flag: Some(PickFlag::None),
            keywords: vec!["Travel".to_string(), "OldTag".to_string()],
            title: Some("Original Title".to_string()),
            caption: Some("Original Caption".to_string()),
            ..Default::default()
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
            creator: Some("Sam Lee".to_string()),
            copyright: None,
            usage_terms: None,
            date_created: None,
            date_shift_seconds: Some(3600),
        };
        let base = read_xmp_file(&xmp_path).unwrap();
        let patched = compute_patched_metadata(base, &patch, Some("2026-07-14T10:00:00Z"));
        let updated = write_xmp_merged_metadata(&xmp_path, &patched).unwrap();
        assert_eq!(updated.rating, Some(5));
        assert_eq!(updated.pick_flag, Some(PickFlag::Pick));
        assert_eq!(updated.label.as_deref(), Some("Blue"));
        assert_eq!(updated.title.as_deref(), Some("Original Title"));
        assert_eq!(updated.caption, None);
        assert_eq!(updated.creator.as_deref(), Some("Sam Lee"));
        assert_eq!(updated.date_created.as_deref(), Some("2026-07-14T11:00:00Z"));
        assert_eq!(updated.keywords, vec!["Travel", "Alps", "Summer"]);
    }

    #[test]
    fn dual_sync_rrdata_preserves_adjustments_and_masks() {
        let tmp = tempfile::tempdir().unwrap();
        let xmp_path = tmp.path().join("IMG_042.xmp");
        let rr_path = tmp.path().join("IMG_042.ARW.rrdata");
        std::fs::write(
            &rr_path,
            r#"{"version":2,"rating":1,"adjustments":{"exposure":0.75,"contrast":12},"masks":[{"id":"m1"}]}"#,
        )
        .unwrap();

        let meta = XmpMetadata {
            rating: Some(5),
            pick_flag: Some(PickFlag::Pick),
            label: Some("Red".to_string()),
            keywords: vec!["Portrait".to_string()],
            title: Some("Studio".to_string()),
            creator: Some("Maya".to_string()),
            copyright: Some("(c) 2026 Maya".to_string()),
            ..Default::default()
        };
        write_photo_sidecar_metadata(&xmp_path, Some(&rr_path), SidecarSyncMode::DualSync, &meta)
            .unwrap();

        let rr_json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&rr_path).unwrap()).unwrap();
        assert_eq!(rr_json["adjustments"]["exposure"], 0.75);
        assert_eq!(rr_json["adjustments"]["contrast"], 12);
        assert_eq!(rr_json["masks"][0]["id"], "m1");
        assert_eq!(rr_json["rating"], 5);
        assert_eq!(rr_json["pickFlag"], "pick");
        assert_eq!(rr_json["label"], "Red");
        assert_eq!(rr_json["tags"][0], "Portrait");
        assert_eq!(rr_json["creator"], "Maya");

        let xmp_read = read_xmp_file(&xmp_path).unwrap();
        assert_eq!(xmp_read.rating, Some(5));
        assert_eq!(xmp_read.creator.as_deref(), Some("Maya"));
    }

    #[test]
    fn reads_embedded_xmp_from_jpeg_and_png() {
        let tmp = tempfile::tempdir().unwrap();
        let xmp_xml = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmp:Rating="4"><dc:subject><rdf:Bag><rdf:li>EmbeddedTag</rdf:li></rdf:Bag></dc:subject></rdf:Description></rdf:RDF></x:xmpmeta>"#;

        // Synthetic JPEG with APP1 XMP segment
        let mut jpg = vec![0xff, 0xd8];
        let mut app1 = Vec::new();
        app1.extend_from_slice(b"http://ns.adobe.com/xap/1.0/\0");
        app1.extend_from_slice(xmp_xml.as_bytes());
        let seg_len = (app1.len() + 2) as u16;
        jpg.extend_from_slice(&[0xff, 0xe1]);
        jpg.extend_from_slice(&seg_len.to_be_bytes());
        jpg.extend_from_slice(&app1);
        jpg.extend_from_slice(&[0xff, 0xd9]);
        let jpg_path = tmp.path().join("emb.jpg");
        std::fs::write(&jpg_path, jpg).unwrap();
        let meta = read_embedded_xmp_metadata(&jpg_path).unwrap();
        assert_eq!(meta.rating, Some(4));
        assert_eq!(meta.keywords, vec!["EmbeddedTag"]);

        // Synthetic PNG with iTXt XMP chunk
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut itxt = b"XML:com.adobe.xmp\0\0\0\0\0".to_vec();
        itxt.extend_from_slice(xmp_xml.as_bytes());
        png.extend_from_slice(&(itxt.len() as u32).to_be_bytes());
        png.extend_from_slice(b"iTXt");
        png.extend_from_slice(&itxt);
        png.extend_from_slice(&[0, 0, 0, 0]);
        let png_path = tmp.path().join("emb.png");
        std::fs::write(&png_path, png).unwrap();
        let meta_png = read_embedded_xmp_metadata(&png_path).unwrap();
        assert_eq!(meta_png.rating, Some(4));
        assert_eq!(meta_png.keywords, vec!["EmbeddedTag"]);
    }
}
