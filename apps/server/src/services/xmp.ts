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
