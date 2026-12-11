import { createRootRoute, HeadContent, Link, Outlet, Scripts } from '@tanstack/react-router'
import type { ReactNode } from 'react'
import { Footer } from '~/components/Footer'
import { Header } from '~/components/Header'
import { websiteLd } from '~/lib/seo'
import displayFont from '@fontsource-variable/big-shoulders-display/files/big-shoulders-display-latin-wght-normal.woff2?url'
import appCss from '~/styles.css?url'

export const Route = createRootRoute({
  head: () => ({
    meta: [
      { charSet: 'utf-8' },
      { name: 'viewport', content: 'width=device-width, initial-scale=1' },
      { name: 'color-scheme', content: 'light dark' },
      { name: 'application-name', content: 'Jellocal' },
      { name: 'apple-mobile-web-app-title', content: 'Jellocal' },
    ],
    links: [
      { rel: 'stylesheet', href: appCss },
      // The headline face: fetched with the CSS rather than after it, so the hero paints sooner.
      { rel: 'preload', href: displayFont, as: 'font', type: 'font/woff2', crossOrigin: 'anonymous' },
      { rel: 'icon', href: '/favicon.svg', type: 'image/svg+xml' },
      { rel: 'icon', href: '/favicon-32.png', type: 'image/png', sizes: '32x32' },
      { rel: 'apple-touch-icon', href: '/apple-touch-icon.png', sizes: '180x180' },
      { rel: 'manifest', href: '/site.webmanifest' },
    ],
    scripts: [websiteLd()],
  }),
  component: RootLayout,
  notFoundComponent: NotFound,
  shellComponent: RootDocument,
})

function RootDocument({ children }: { children: ReactNode }) {
  return (
    <html lang="en">
      <head>
        {/* Both theme colors live here: head() keeps only one meta per name. */}
        <meta name="theme-color" content="#fcfaf8" media="(prefers-color-scheme: light)" />
        <meta name="theme-color" content="#0e0a09" media="(prefers-color-scheme: dark)" />
        <HeadContent />
      </head>
      <body className="flex min-h-dvh flex-col antialiased">
        <a
          href="#content"
          className="sr-only focus:not-sr-only focus:fixed focus:top-3 focus:left-3 focus:z-50 focus:rounded-lg focus:px-3 focus:py-2 focus:text-sm focus:font-medium"
          style={{ backgroundColor: 'var(--surface)', color: 'var(--fg)' }}
        >
          Skip to content
        </a>
        {children}
        <Scripts />
      </body>
    </html>
  )
}

function RootLayout() {
  return (
    <>
      <Header />
      <main id="content" className="flex-1">
        <Outlet />
      </main>
      <Footer />
    </>
  )
}

function NotFound() {
  return (
    <section className="mx-auto flex max-w-2xl flex-col items-center px-6 py-28 text-center">
      {/* Not-found matches have no route head(); React hoists these into <head>. */}
      <title>Page not found | Jellocal</title>
      <meta name="robots" content="noindex" />
      <p className="font-mono text-xs tracking-widest uppercase" style={{ color: 'var(--accent)' }}>
        404
      </p>
      <h1 className="mt-3 text-3xl font-bold tracking-tight" style={{ color: 'var(--fg)' }}>
        Page not found
      </h1>
      <p className="mt-3 text-base" style={{ color: 'var(--fg-muted)' }}>
        The page you asked for isn&apos;t here. Head back to the overview or browse the changelog.
      </p>
      <div className="mt-8 flex items-center gap-3">
        <Link
          to="/"
          className="rounded-lg px-4 py-2.5 text-sm font-medium transition"
          style={{ backgroundColor: 'var(--accent-solid)', color: 'var(--accent-fg)' }}
        >
          Go home
        </Link>
        <Link
          to="/changelog"
          className="rounded-xl border px-4 py-2.5 text-sm font-medium transition"
          style={{ borderColor: 'var(--border-strong)', color: 'var(--fg)' }}
        >
          Changelog
        </Link>
      </div>
    </section>
  )
}
