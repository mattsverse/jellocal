import { createFileRoute } from '@tanstack/react-router'
import { buildFullMarkdown } from '~/lib/markdown'

const body = buildFullMarkdown({ includeChangelog: false })

export const Route = createFileRoute('/index.md')({
  server: {
    handlers: {
      GET: () =>
        new Response(body, {
          headers: {
            'Content-Type': 'text/markdown; charset=utf-8',
            'Cache-Control': 'public, max-age=3600',
          },
        }),
    },
  },
})
