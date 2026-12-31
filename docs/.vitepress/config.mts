import { defineConfig } from 'vitepress';

export default defineConfig({
  title: 'Eridani Photo Manager',
  description:
    'User manual for the folder-first tiered photo archive, RAW culling, cloud sync, and publishing control plane.',
  base: '/eridani-photo-manager/',
  cleanUrls: true,
  appearance: 'dark',
  lastUpdated: true,

  head: [
    ['link', { rel: 'icon', type: 'image/svg+xml', href: '/eridani-photo-manager/favicon.svg' }],
    ['meta', { name: 'theme-color', content: '#0b0c0f' }],
  ],

  themeConfig: {
    logo: { light: '/logo-light.svg', dark: '/logo.svg', alt: 'Eridani' },
    siteTitle: 'Eridani',

    search: {
      provider: 'local',
    },

    nav: [
      { text: 'Guide', link: '/guide/getting-started' },
      { text: 'Setup', link: '/setup/folder-structure' },
      { text: 'Workflows', link: '/workflows/ingest' },
      { text: 'Reference', link: '/reference/cli-and-config' },
    ],

    sidebar: [
      {
        text: 'Getting Started',
        collapsed: false,
        items: [
          { text: 'Installation & First Launch', link: '/guide/getting-started' },
          { text: 'Safe Local Sandbox', link: '/guide/sandbox' },
          { text: 'Core Concepts', link: '/guide/core-concepts' },
        ],
      },
      {
        text: 'Setup Guides',
        collapsed: false,
        items: [
          { text: 'Folder Layouts & Multi-Exports', link: '/setup/folder-structure' },
          { text: 'Cloud & Cold Storage', link: '/setup/cloud-storage' },
          { text: 'RAW Editors & Sidecars', link: '/setup/raw-editors' },
          { text: 'Publish Profiles & Immich', link: '/setup/publish-profiles' },
        ],
      },
      {
        text: 'Daily Workflows',
        collapsed: false,
        items: [
          { text: 'Camera & SD Card Ingest', link: '/workflows/ingest' },
          { text: 'Browsing, Culling & Search', link: '/workflows/culling-and-search' },
          { text: 'Collections & Quick Export', link: '/workflows/collections-and-export' },
          { text: 'Sync, Conflicts & Offload', link: '/workflows/sync-and-offload' },
        ],
      },
      {
        text: 'Reference',
        collapsed: false,
        items: [
          { text: 'CLI Flags, Config & Cache', link: '/reference/cli-and-config' },
          { text: 'Keyboard Shortcuts', link: '/reference/shortcuts' },
          { text: 'Troubleshooting & FAQ', link: '/reference/troubleshooting' },
        ],
      },
    ],

    socialLinks: [
      { icon: 'github', link: 'https://github.com/marijnio/eridani-photo-manager' },
    ],

    editLink: {
      pattern: 'https://github.com/marijnio/eridani-photo-manager/edit/main/docs/:path',
      text: 'Edit this page on GitHub',
    },

    outline: {
      level: [2, 3],
    },

    footer: {
      message: 'Open-source folder-first photo archive control plane.',
      copyright: 'Eridani Photo Manager',
    },
  },
});
