import { createFileRoute } from '@tanstack/react-router'
import { SITE_URL } from '~/lib/seo'

const PRODUCTION_HOST = new URL(SITE_URL).hostname

// Explicitly welcome both traditional search engines and AI search / answer engine crawlers on prod.
const PROD_ROBOTS = [
  'User-agent: *',
  'Allow: /',
  '',
  '# AI search & answer engine crawlers',
  'User-agent: OAI-SearchBot',
  'Allow: /',
  '',
  'User-agent: ChatGPT-User',
  'Allow: /',
  '',
  'User-agent: GPTBot',
  'Allow: /',
  '',
  'User-agent: ClaudeBot',
  'Allow: /',
  '',
  'User-agent: Claude-SearchBot',
  'Allow: /',
  '',
  'User-agent: PerplexityBot',
  'Allow: /',
  '',
  'User-agent: Google-Extended',
  'Allow: /',
  '',
  'User-agent: Applebot-Extended',
  'Allow: /',
  '',
  `Sitemap: ${SITE_URL}/sitemap.xml`,
  `# Machine-readable overview: ${SITE_URL}/llms.txt`,
  '',
].join('\n')

// Preview URLs (*.workers.dev, localhost) must never be indexed. Their pages all answer with
// `X-Robots-Tag: noindex`, and crawlers have to be let in to read it: a URL they're kept out of
// can still be indexed from links to it, such as the one in each PR.
const PREVIEW_ROBOTS = [
  '# A preview: every page here is noindex.',
  'User-agent: *',
  'Allow: /',
  '',
].join('\n')

export const Route = createFileRoute('/robots.txt')({
  server: {
    handlers: {
      GET: ({ request }) => {
        const rawHost = request.headers.get('host') ?? new URL(request.url).hostname
        const host = rawHost.split(':')[0]?.toLowerCase()
        const isProd = host === PRODUCTION_HOST
        const headers: Record<string, string> = {
          'Content-Type': 'text/plain; charset=utf-8',
          'Cache-Control': isProd ? 'public, max-age=3600' : 'no-store',
        }
        if (!isProd) {
          headers['X-Robots-Tag'] = 'noindex, nofollow, noarchive'
        }
        return new Response(isProd ? PROD_ROBOTS : PREVIEW_ROBOTS, { headers })
      },
    },
  },
})
