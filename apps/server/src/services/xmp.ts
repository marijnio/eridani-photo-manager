import fs from 'node:fs/promises';
import { XmpMetadata } from '@eridani/shared';

function decodeXmlEntities(value: string): string {
  return value
    .replace(/&amp;/g, '&')
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&apos;/g, "'");
}

function extractAttrOrTag(xml: string, name: string): string | undefined {
  const attrRegex = new RegExp(`${name}\\s*=\\s*"([^"]*)"`, 'i');
  const attrMatch = xml.match(attrRegex);
  if (attrMatch && attrMatch[1] !== undefined) {
    return decodeXmlEntities(attrMatch[1].trim());
  }
  const tagRegex = new RegExp(`<${name}[^>]*>([^<]+)</${name}>`, 'i');
  const tagMatch = xml.match(tagRegex);
  if (tagMatch && tagMatch[1] !== undefined) {
    return decodeXmlEntities(tagMatch[1].trim());
  }
  return undefined;
}

function extractBagItems(xml: string, parentTag: string): string[] {
  const blockRegex = new RegExp(`<${parentTag}[^>]*>([\\s\\S]*?)</${parentTag}>`, 'i');
  const blockMatch = xml.match(blockRegex);
  if (!blockMatch) return [];
  const items: string[] = [];
  const liRegex = /<rdf:li[^>]*>([^<]+)<\/rdf:li>/gi;
  let match: RegExpExecArray | null;
  while ((match = liRegex.exec(blockMatch[1])) !== null) {
    const val = decodeXmlEntities(match[1].trim());
    if (val) items.push(val);
  }
  return items;
}

export function parseXmpContent(xml: string): XmpMetadata {
  const ratingRaw = extractAttrOrTag(xml, 'xmp:Rating');
  let rating: number | undefined;
  let pickFlag: 'pick' | 'reject' | 'none' = 'none';

  if (ratingRaw !== undefined) {
    const parsed = Number(ratingRaw);
    if (!Number.isNaN(parsed)) {
      if (parsed === -1) {
        // RapidRAW & Lightroom convention: rating -1 denotes Rejected
        pickFlag = 'reject';
      } else if (parsed >= 0 && parsed <= 5) {
        rating = parsed;
      }
    }
  }

  const digiKamPick = extractAttrOrTag(xml, 'digiKam:PickLabel');
  if (digiKamPick === '3') pickFlag = 'pick';
  else if (digiKamPick === '1') pickFlag = 'reject';

  const crsPick = extractAttrOrTag(xml, 'xmpDM:good') ?? extractAttrOrTag(xml, 'crs:Pick');
  if (crsPick === 'true' || crsPick === '1') pickFlag = 'pick';
  else if (crsPick === 'false' || crsPick === '-1') pickFlag = 'reject';

  const label = extractAttrOrTag(xml, 'xmp:Label') || undefined;

  const subjectKeywords = extractBagItems(xml, 'dc:subject');
  const hierarchicalKeywords = extractBagItems(xml, 'lr:hierarchicalSubject');
  const keywords = Array.from(new Set([...subjectKeywords, ...hierarchicalKeywords]));

  const titleList = extractBagItems(xml, 'dc:title');
  const descList = extractBagItems(xml, 'dc:description');

  return {
    rating,
    label,
    pickFlag,
    keywords,
    title: titleList[0],
    caption: descList[0],
  };
}

export async function readXmpFile(filePath: string): Promise<XmpMetadata | undefined> {
  try {
    const content = await fs.readFile(filePath, 'utf8');
    return parseXmpContent(content);
  } catch {
    return undefined;
  }
}

function normalizeStringList(value: unknown): string[] {
  if (!Array.isArray(value)) return [];
  const out: string[] = [];
  for (const item of value) {
    if (typeof item === 'string') {
      const trimmed = item.trim();
      if (trimmed) out.push(trimmed);
    }
  }
  return Array.from(new Set(out));
}

export function parseRrdataMetadata(raw: string): XmpMetadata | undefined {
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return undefined;
  }
  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    return undefined;
  }

  const obj = parsed as Record<string, unknown>;
  let rating: number | undefined;
  let pickFlag: 'pick' | 'reject' | 'none' = 'none';

  if (typeof obj.rating === 'number' && !Number.isNaN(obj.rating)) {
    if (obj.rating === -1) {
      pickFlag = 'reject';
    } else if (obj.rating >= 0 && obj.rating <= 5) {
      rating = obj.rating;
    }
  }

  const flagVal = obj.pickFlag ?? obj.flag;
  if (flagVal === 'pick' || flagVal === 1 || flagVal === true) pickFlag = 'pick';
  else if (flagVal === 'reject' || flagVal === -1 || flagVal === false) pickFlag = 'reject';

  const labelRaw = obj.label ?? obj.colorLabel;
  const label = typeof labelRaw === 'string' && labelRaw.trim() ? labelRaw.trim() : undefined;

  const keywords = normalizeStringList(obj.tags ?? obj.keywords);

  const title = typeof obj.title === 'string' && obj.title.trim() ? obj.title.trim() : undefined;
  const captionRaw = obj.caption ?? obj.description;
  const caption =
    typeof captionRaw === 'string' && captionRaw.trim() ? captionRaw.trim() : undefined;

  if (
    rating === undefined &&
    label === undefined &&
    pickFlag === 'none' &&
    keywords.length === 0 &&
    title === undefined &&
    caption === undefined
  ) {
    return undefined;
  }

  return {
    rating,
    label,
    pickFlag,
    keywords,
    title,
    caption,
  };
}

export async function readRrdataMetadata(filePath: string): Promise<XmpMetadata | undefined> {
  try {
    const content = await fs.readFile(filePath, 'utf8');
    return parseRrdataMetadata(content);
  } catch {
    return undefined;
  }
}

export function mergeSidecarMetadata(
  xmp?: XmpMetadata,
  rrdata?: XmpMetadata,
  prefer: 'xmp' | 'rrdata' = 'xmp',
): XmpMetadata | undefined {
  if (!xmp && !rrdata) return undefined;
  if (!xmp) return rrdata;
  if (!rrdata) return xmp;

  const primary = prefer === 'rrdata' ? rrdata : xmp;
  const secondary = prefer === 'rrdata' ? xmp : rrdata;

  const pickFlag =
    primary.pickFlag && primary.pickFlag !== 'none'
      ? primary.pickFlag
      : (secondary.pickFlag ?? 'none');

  return {
    rating: primary.rating !== undefined && primary.rating > 0 ? primary.rating : (secondary.rating ?? primary.rating),
    label: primary.label ?? secondary.label,
    pickFlag,
    keywords: Array.from(new Set([...primary.keywords, ...secondary.keywords])),
    title: primary.title ?? secondary.title,
    caption: primary.caption ?? secondary.caption,
  };
}
