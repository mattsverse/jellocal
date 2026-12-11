import { createFileRoute, Link } from '@tanstack/react-router'
import { changelog, site } from 'content-collections'
import { ArrowLeft, ArrowUpRight } from 'lucide-react'
import { breadcrumbLd, pageSeo, REPO_URL } from '~/lib/seo'

const TITLE = `${site.title} changelog: desktop Jellyfin client releases`
const DESCRIPTION = `Release notes and version history for ${site.title}, the open-source desktop Jellyfin client.`

export const Route = createFileRoute('/changelog')({
  head: () => {
    const seo = pageSeo({
      title: TITLE,
      description: DESCRIPTION,
      path: '/changelog',
      markdownPath: '/changelog.md',
    })
    return {
      ...seo,
      scripts: [
        breadcrumbLd([
          { name: 'Home', path: '/' },
          { name: 'Changelog', path: '/changelog' },
        ]),
      ],
    }
  },
  component: ChangelogPage,
})

function ChangelogPage() {
  return (
    <div className="mx-auto max-w-5xl px-5 py-14 sm:px-8 sm:py-20">
      <Link
        to="/"
        className="inline-flex items-center gap-1.5 text-sm font-medium transition hover:underline"
        style={{ color: 'var(--accent)' }}
      >
        <ArrowLeft className="h-4 w-4" aria-hidden="true" />
        <span>Back to {site.title}</span>
      </Link>

      <header className="mt-6 border-b pb-8" style={{ borderColor: 'var(--border)' }}>
        <h1 className="page-title text-3xl font-bold tracking-tight sm:text-4xl" style={{ color: 'var(--fg)' }}>
          Changelog
        </h1>
        <p className="mt-2 text-base" style={{ color: 'var(--fg-muted)' }}>
          Release notes for every stable version of {site.title}.
        </p>
      </header>

      <div className="divide-y" style={{ borderColor: 'var(--border)' }}>
        {changelog.releases.map((entry) => (
          <article
            key={entry.version}
            id={`v${entry.version}`}
            className="grid scroll-mt-24 gap-6 py-10 md:grid-cols-12"
            style={{ borderColor: 'var(--border)' }}
          >
            <div className="md:col-span-3">
              <h2 className="font-mono text-lg font-semibold" style={{ color: 'var(--fg)' }}>
                v{entry.version}
              </h2>
              <time
                dateTime={entry.date}
                className="mt-1 block text-xs"
                style={{ color: 'var(--fg-faint)' }}
              >
                {entry.date}
              </time>

              <div className="mt-3 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs font-medium">
                <a
                  href={`${REPO_URL}/releases/tag/v${entry.version}`}
                  target="_blank"
                  rel="noopener noreferrer"
                  className="inline-flex items-center gap-0.5 transition hover:underline"
                  style={{ color: 'var(--accent)' }}
                >
                  <span>Release</span>
                  <ArrowUpRight className="h-3 w-3" aria-hidden="true" />
                </a>
                {entry.compareUrl ? (
                  <a
                    href={entry.compareUrl}
                    target="_blank"
                    rel="noopener noreferrer"
                    className="inline-flex items-center gap-0.5 transition hover:underline"
                    style={{ color: 'var(--fg-muted)' }}
                  >
                    <span>Diff</span>
                    <ArrowUpRight className="h-3 w-3" aria-hidden="true" />
                  </a>
                ) : null}
              </div>
            </div>

            <div
              className="prose-copy text-sm md:col-span-9"
              dangerouslySetInnerHTML={{ __html: entry.html }}
            />
          </article>
        ))}
      </div>
    </div>
  )
}
