import { Link } from '@tanstack/react-router'
import { release, site } from 'content-collections'
import { RELEASES_URL, REPO_URL } from '~/lib/seo'

export function Footer() {
  return (
    <footer className="border-t" style={{ borderColor: 'var(--border)' }}>
      <div className="mx-auto flex max-w-5xl flex-col gap-4 px-5 py-10 text-xs sm:flex-row sm:items-center sm:justify-between sm:px-8">
        <p style={{ color: 'var(--fg-muted)' }}>
          <span className="font-medium" style={{ color: 'var(--fg)' }}>
            {site.title} {release.version}
          </span>{' '}
          · Independent, MIT-licensed desktop client for Jellyfin.
        </p>

        <nav
          aria-label="Footer"
          className="flex flex-wrap items-center gap-x-5 gap-y-2"
          style={{ color: 'var(--fg-muted)' }}
        >
          <Link to="/changelog" className="transition hover:underline">
            Changelog
          </Link>
          <a
            href={RELEASES_URL}
            target="_blank"
            rel="noopener noreferrer"
            className="transition hover:underline"
          >
            Releases
          </a>
          <a
            href={REPO_URL}
            target="_blank"
            rel="noopener noreferrer"
            className="transition hover:underline"
          >
            GitHub
          </a>
          <a
            href={`${REPO_URL}/blob/main/LICENSE`}
            target="_blank"
            rel="noopener noreferrer"
            className="transition hover:underline"
          >
            MIT License
          </a>
        </nav>
      </div>
    </footer>
  )
}
