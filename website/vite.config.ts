import { cloudflare } from '@cloudflare/vite-plugin'
import contentCollections from '@content-collections/vite'
import tailwindcss from '@tailwindcss/vite'
import { tanstackStart } from '@tanstack/react-start/plugin/vite'
import viteReact from '@vitejs/plugin-react'
import { readdirSync } from 'node:fs'
import { defineConfig } from 'vite'

// Every guide in content/guides is a page at /<file name> (src/routes/$slug.tsx).
const guidePages = readdirSync(new URL('./content/guides', import.meta.url))
  .filter((file) => file.endsWith('.md'))
  .map((file) => ({ path: `/${file.slice(0, -'.md'.length)}` }))

export default defineConfig({
  resolve: { tsconfigPaths: true },
  plugins: [
    contentCollections(),
    // The worker runs TanStack Start's server entry (wrangler.jsonc's `main`) as the SSR environment.
    cloudflare({ viteEnvironment: { name: 'ssr' } }),
    tailwindcss(),
    tanstackStart({
      // Every page and feed is rendered to static HTML at build time and served from Cloudflare's
      // asset cache, so crawlers and answer engines get complete HTML with no worker in the way.
      // robots.txt stays dynamic: it closes preview URLs to crawlers (src/routes/robots[.]txt.ts).
      prerender: {
        enabled: true,
        crawlLinks: false,
        failOnError: true,
      },
      pages: [
        { path: '/' },
        { path: '/changelog' },
        { path: '/sitemap.xml' },
        { path: '/llms.txt' },
        { path: '/llms-full.txt' },
        { path: '/index.md' },
        { path: '/changelog.md' },
        ...guidePages,
      ],
    }),
    viteReact(),
  ],
})
