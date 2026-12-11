import { createFileRoute } from '@tanstack/react-router'
import { buildChangelogMarkdown } from '~/lib/markdown'

const body = buildChangelogMarkdown()

export const Route = createFileRoute('/changelog.md')({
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
