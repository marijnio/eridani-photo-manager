export const DOCS_BASE_URL = 'https://marijnio.github.io/eridani-photo-manager';

export function docsUrl(path = ''): string {
  if (!path) return `${DOCS_BASE_URL}/`;
  const normalized = path.startsWith('/') ? path : `/${path}`;
  return `${DOCS_BASE_URL}${normalized}`;
}
