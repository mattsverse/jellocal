import { createFileRoute, Link, notFound } from '@tanstack/react-router'
import { ArrowLeft, ArrowRight } from 'lucide-react'
import { guides } from '~/lib/content'
import { articleLd, breadcrumbLd, pageSeo } from '~/lib/seo'

// One page per guide in content/guides, at /<file name>. Static routes (/changelog and the
// feeds) take precedence, so this only matches guide slugs, and 404s anything else.
export const Route = createFileRoute('/$slug')({
  loader: ({ params }) => {
    const guide = guides.find((entry) => entry.slug === params.slug)
    if (!guide) throw notFound()
    return guide
  },
  head: ({ loaderData: guide }) => {
    if (!guide) return {}
    const path = `/${guide.slug}`
    return {
      ...pageSeo({ title: guide.title, description: guide.description, path }),
      scripts: [
        articleLd(guide),
        breadcrumbLd([
          { name: 'Home', path: '/' },
          { name: guide.heading, path },
        ]),
      ],
    }
  },
  component: GuidePage,
})

// Fixed to UTC and English, so the prerendered page and the hydrated one agree.
const formatDate = (date: string) =>
  new Date(`${date}T00:00:00Z`).toLocaleDateString('en-US', {
    year: 'numeric',
    month: 'long',
    day: 'numeric',
    timeZone: 'UTC',
  })

function GuidePage() {
  const guide = Route.useLoaderData()
  const others = guides.filter((entry) => entry.slug !== guide.slug)

  return (
    <div className="mx-auto max-w-3xl px-5 py-14 sm:px-8 sm:py-20">
      <Link
        to="/"
        className="inline-flex items-center gap-1.5 text-sm font-medium transition hover:underline"
        style={{ color: 'var(--accent)' }}
      >
        <ArrowLeft className="h-4 w-4" aria-hidden="true" />
        <span>Back to Jellocal</span>
      </Link>

      <article className="mt-6">
        <header className="border-b pb-8" style={{ borderColor: 'var(--border)' }}>
          <h1 className="page-title text-3xl font-bold tracking-tight sm:text-4xl" style={{ color: 'var(--fg)' }}>
            {guide.heading}
          </h1>
          <p className="mt-3 text-base" style={{ color: 'var(--fg-muted)' }}>
            {guide.description}
          </p>
          <p className="mt-4 text-sm" style={{ color: 'var(--fg-faint)' }}>
            Updated <time dateTime={guide.updated}>{formatDate(guide.updated)}</time>
          </p>
        </header>

        <div
          className="prose-copy mt-8 text-[15px]"
          dangerouslySetInnerHTML={{ __html: guide.html }}
        />
      </article>

      <nav aria-labelledby="more-guides" className="mt-16 border-t pt-8" style={{ borderColor: 'var(--border)' }}>
        <h2 id="more-guides" className="text-base font-semibold" style={{ color: 'var(--fg)' }}>
          More about Jellocal
        </h2>
        <ul className="mt-4 divide-y" style={{ borderColor: 'var(--border)' }}>
          {others.map((entry) => (
            <li key={entry.slug} className="py-3" style={{ borderColor: 'var(--border)' }}>
              <Link
                to="/$slug"
                params={{ slug: entry.slug }}
                className="group inline-flex items-center gap-1.5 text-sm font-medium"
                style={{ color: 'var(--accent)' }}
              >
                <span className="group-hover:underline">{entry.heading}</span>
                <ArrowRight className="h-3.5 w-3.5" aria-hidden="true" />
              </Link>
              <p className="mt-0.5 text-sm" style={{ color: 'var(--fg-muted)' }}>
                {entry.summary}
              </p>
            </li>
          ))}
        </ul>
      </nav>
    </div>
  )
}
