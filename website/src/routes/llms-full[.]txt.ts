import { createFileRoute } from '@tanstack/react-router'
import { buildFullMarkdown } from '~/lib/markdown'

const body = buildFullMarkdown({ includeChangelog: true })

export const Route = createFileRoute('/llms-full.txt')({
  server: {
    handlers: {
      GET: () =>
        new Response(body, {
          headers: {
            'Content-Type': 'text/plain; charset=utf-8',
            'Cache-Control': 'public, max-age=3600',
          },
        }),
    },
  },
})
