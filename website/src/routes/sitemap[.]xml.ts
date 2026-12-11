import { createFileRoute } from '@tanstack/react-router'
import { changelog } from 'content-collections'
import { guides } from '~/lib/content'
import { absoluteUrl } from '~/lib/seo'

const lastmod = changelog.releases[0]?.date

const entries = [
  // The home page and changelog change with each release; a guide has no date of its own.
  { path: '/', changefreq: 'weekly', priority: '1.0', lastmod },
  { path: '/changelog', changefreq: 'weekly', priority: '0.8', lastmod },
  ...guides.map((guide) => ({
    path: `/${guide.slug}`,
    changefreq: 'monthly',
    priority: '0.7',
    lastmod: guide.updated,
  })),
]

const xml = [
  '<?xml version="1.0" encoding="UTF-8"?>',
  '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">',
  ...entries.map(
    (entry) =>
      [
        '  <url>',
        `    <loc>${absoluteUrl(entry.path)}</loc>`,
        ...(entry.lastmod ? [`    <lastmod>${entry.lastmod}</lastmod>`] : []),
        `    <changefreq>${entry.changefreq}</changefreq>`,
        `    <priority>${entry.priority}</priority>`,
        '  </url>',
      ].join('\n'),
  ),
  '</urlset>',
  '',
].join('\n')

export const Route = createFileRoute('/sitemap.xml')({
  server: {
    handlers: {
      GET: () =>
        new Response(xml, {
          headers: {
            'Content-Type': 'application/xml; charset=utf-8',
            'Cache-Control': 'public, max-age=3600',
          },
        }),
    },
  },
})
