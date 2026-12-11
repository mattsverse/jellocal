import { defineCollection, defineConfig, defineSingleton } from '@content-collections/core'
import { compileMarkdown } from '@content-collections/markdown'
import { z } from 'zod'

// Everything the site says lives in content/ (and, for releases, in the repository's own
// CHANGELOG.md and release-please manifest), so copy changes never touch components.

const site = defineSingleton({
  name: 'site',
  filePath: 'content/site.md',
  schema: z.object({
    title: z.string(),
    tagline: z.string(),
    description: z.string().max(160),
    keywords: z.array(z.string()),
    hero: z.object({ title: z.string(), lede: z.string() }),
    // The body is the Markdown versions' introduction (/index.md, /llms-full.txt).
    content: z.string(),
  }),
})

const features = defineCollection({
  name: 'features',
  directory: 'content/features',
  include: '*.md',
  schema: z.object({
    title: z.string(),
    summary: z.string(),
    // An app screenshot that shows this feature; those features get a scene of their own.
    screen: z.enum(['library', 'detail', 'offline']).optional(),
    // A guide (content/guides file name) that goes into it further.
    guide: z.string().optional(),
    order: z.number(),
    content: z.string(),
  }),
  // A feature is its title and summary; there's no body to render.
  transform: (document) => ({ ...document, slug: document._meta.path }),
})

const faqs = defineCollection({
  name: 'faqs',
  directory: 'content/faq',
  include: '*.md',
  schema: z.object({ question: z.string(), order: z.number(), content: z.string() }),
  transform: async (document, context) => ({
    ...document,
    slug: document._meta.path,
    html: await compileMarkdown(context, document),
    // FAQPage JSON-LD wants the answer as plain text: links become their text, emphasis and
    // code marks go (an underscore only at a word's edge, so x86_64 survives), and lines a
    // paragraph was wrapped at join back up.
    text: document.content
      .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
      .replace(/[`*]|\b_|_\b/g, '')
      .trim()
      .split(/\n{2,}/)
      .map((paragraph) => paragraph.replace(/\s*\n\s*/g, ' '))
      .join('\n\n'),
  }),
})

const install = defineCollection({
  name: 'installMethods',
  directory: 'content/install',
  include: '*.md',
  schema: z.object({
    platform: z.string(),
    label: z.string(),
    command: z.string().optional(),
    // A file from the release (`{version}` is filled in), or with no file the release page.
    download: z.object({ label: z.string(), file: z.string().optional() }).optional(),
    guide: z.string().optional(),
    order: z.number(),
    content: z.string(),
  }),
  transform: async (document, context) => ({
    ...document,
    html: await compileMarkdown(context, document),
  }),
})

// Pages for one platform or task, each at /<file name>.
const guides = defineCollection({
  name: 'guides',
  directory: 'content/guides',
  include: '*.md',
  schema: z.object({
    title: z.string().max(60),
    heading: z.string(),
    description: z.string().max(160),
    summary: z.string(),
    platform: z.enum(['macOS', 'Linux', 'Windows']).optional(),
    // When the guide was last checked against the app, as YYYY-MM-DD (quoted, so YAML keeps it
    // a string). Shown as the article's dateModified and the sitemap's lastmod.
    updated: z.string().regex(/^\d{4}-\d{2}-\d{2}$/),
    order: z.number(),
    content: z.string(),
  }),
  transform: async (document, context) => ({
    ...document,
    slug: document._meta.path,
    html: await compileMarkdown(context, document),
  }),
})

// release-please's manifest holds the version last released, which is what jellocal.com offers.
const release = defineSingleton({
  name: 'release',
  filePath: '../.release-please-manifest.json',
  parser: 'json',
  schema: z.object({ '.': z.string() }),
  transform: (document) => ({ version: document['.'] }),
})

const versionHeading = /^## \[?(\d+\.\d+\.\d+)\]?(?:\(([^)]+)\))? \((\d{4}-\d{2}-\d{2})\)$/

// The changelog page is the repository's CHANGELOG.md, one entry per release.
const changelog = defineSingleton({
  name: 'changelog',
  filePath: '../CHANGELOG.md',
  schema: z.object({ content: z.string() }),
  transform: async (document, context) => {
    const releases: Array<{ version: string; date: string; compareUrl?: string; body: string }> = []
    for (const line of document.content.split('\n')) {
      const heading = versionHeading.exec(line)
      if (heading) {
        const [, version, compareUrl, date] = heading
        releases.push({ version: version!, date: date!, compareUrl, body: '' })
      } else if (releases.length > 0) {
        releases[releases.length - 1]!.body += `${line}\n`
      }
    }
    return {
      releases: await Promise.all(
        releases.map(async (entry) => ({
          version: entry.version,
          date: entry.date,
          ...(entry.compareUrl ? { compareUrl: entry.compareUrl } : {}),
          // Each release is an h2 on the page, so its "### Features" stays an h3 under it.
          html: await compileMarkdown(context, {
            _meta: { ...document._meta, path: `${document._meta.path}#${entry.version}` },
            content: entry.body.trim(),
          }),
          markdown: entry.body.trim(),
        })),
      ),
    }
  },
})

export default defineConfig({ content: [site, features, faqs, install, guides, release, changelog] })
