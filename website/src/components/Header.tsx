import { Link } from '@tanstack/react-router'
import { site } from 'content-collections'
import { ArrowUpRight } from 'lucide-react'
import { BrandMark } from '~/components/BrandMark'
import { REPO_URL } from '~/lib/seo'

export function Header() {
  return (
    <header
      className="sticky top-0 z-40 border-b backdrop-blur-md"
      style={{
        borderColor: 'var(--border)',
        backgroundColor: 'color-mix(in srgb, var(--bg) 88%, transparent)',
      }}
    >
      <div className="mx-auto flex max-w-5xl items-center justify-between gap-4 px-5 py-3 sm:px-8">
        <Link
          to="/"
          className="inline-flex items-center gap-2.5 text-[15px] font-semibold tracking-tight transition hover:opacity-80"
          style={{ color: 'var(--fg)' }}
        >
          <BrandMark className="h-6 w-6 shrink-0" />
          <span>{site.title}</span>
        </Link>

        {/* Phones keep Install, Changelog and GitHub; Features and FAQ join from sm up. */}
        <nav aria-label="Primary" className="flex items-center gap-0.5 text-sm sm:gap-2">
          <a
            href="/#features"
            className="hidden rounded-md px-2.5 py-1.5 transition hover:opacity-80 sm:inline-block"
            style={{ color: 'var(--fg-muted)' }}
          >
            Features
          </a>
          <a
            href="/#install"
            className="rounded-md px-2 py-1.5 transition hover:opacity-80 sm:px-2.5"
            style={{ color: 'var(--fg-muted)' }}
          >
            Install
          </a>
          <a
            href="/#faq"
            className="hidden rounded-md px-2.5 py-1.5 transition hover:opacity-80 sm:inline-block"
            style={{ color: 'var(--fg-muted)' }}
          >
            FAQ
          </a>
          <Link
            to="/changelog"
            className="rounded-md px-2 py-1.5 transition hover:opacity-80 sm:px-2.5"
            style={{ color: 'var(--fg-muted)' }}
            activeProps={{ style: { color: 'var(--fg)', fontWeight: 600 } }}
          >
            Changelog
          </Link>
          <a
            href={REPO_URL}
            target="_blank"
            rel="noopener noreferrer"
            className="inline-flex items-center gap-1 rounded-md px-2 py-1.5 font-medium sm:ml-1 sm:px-2.5 transition hover:opacity-80"
            style={{ color: 'var(--fg)' }}
          >
            <span>GitHub</span>
            <ArrowUpRight className="h-3.5 w-3.5 opacity-60" aria-hidden="true" />
          </a>
        </nav>
      </div>
    </header>
  )
}
