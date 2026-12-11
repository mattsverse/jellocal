import { createFileRoute, Link } from '@tanstack/react-router'
import { changelog, release, site } from 'content-collections'
import { ArrowRight, ArrowUpRight, ChevronDown } from 'lucide-react'
import { CopyCommand } from '~/components/CopyCommand'
import { GetJellocal } from '~/components/GetJellocal'
import { Screen } from '~/components/Screen'
import { downloadUrl, faqs, features, guideBySlug, installMethods } from '~/lib/content'
import { breadcrumbLd, faqLd, pageSeo, REPO_URL, softwareLd } from '~/lib/seo'

const HOME_TITLE = `${site.title}: ${site.tagline}`

export const Route = createFileRoute('/')({
  head: () => {
    const seo = pageSeo({
      title: HOME_TITLE,
      description: site.description,
      path: '/',
      markdownPath: '/index.md',
    })
    return {
      ...seo,
      scripts: [softwareLd(), faqLd(), breadcrumbLd([{ name: 'Home', path: '/' }])],
    }
  },
  component: HomePage,
})

// Features with a screenshot get a scene each; the rest follow as a short list.
const scenes = features.filter((feature) => feature.screen)
const details = features.filter((feature) => !feature.screen)

function HomePage() {
  const latest = changelog.releases[0]

  return (
    <>
      <section aria-labelledby="hero-title" className="poster poster--hero">
        <div className="mx-auto max-w-5xl px-5 pt-16 text-center sm:px-8 sm:pt-24">
          <h1 id="hero-title" className="poster-title">
            {site.hero.title}
          </h1>
          <p className="poster-lede mx-auto mt-6 max-w-xl text-base leading-relaxed sm:text-lg">
            {site.hero.lede}
          </p>

          <div className="mt-9 flex flex-wrap items-center justify-center gap-3">
            <GetJellocal tone="stock" />
            <a href={REPO_URL} target="_blank" rel="noopener noreferrer" className="line-button line-button--poster">
              <span>Source on GitHub</span>
              <ArrowUpRight className="h-3.5 w-3.5" aria-hidden="true" />
            </a>
          </div>
          <p className="poster-note mt-5 text-xs">
            Version {release.version}. Free and open source, for macOS, Linux and Windows.
          </p>

          <div className="mt-14 sm:mt-20">
            <Screen id="library" priority sizes="(min-width: 1024px) 960px, calc(100vw - 40px)" />
          </div>
        </div>
      </section>

      <div id="features" className="scroll-mt-20">
        {scenes.map((feature, index) => {
          const guide = feature.guide ? guideBySlug(feature.guide) : undefined
          return (
            <section
              key={feature.slug}
              aria-labelledby={`scene-${feature.slug}`}
              className="mx-auto grid max-w-5xl grid-cols-1 items-center gap-8 px-5 py-16 sm:px-8 sm:py-24 md:grid-cols-12 md:gap-12"
            >
              <div className={`md:col-span-5 ${index % 2 ? 'md:order-2' : ''}`}>
                <h2 id={`scene-${feature.slug}`} className="scene-title">
                  {feature.title}
                </h2>
                <p className="mt-5 text-lg leading-relaxed" style={{ color: 'var(--fg-muted)' }}>
                  {feature.summary}
                </p>
                {guide ? (
                  <Link
                    to="/$slug"
                    params={{ slug: guide.slug }}
                    className="mt-6 inline-flex items-center gap-1.5 text-sm font-semibold transition hover:underline"
                    style={{ color: 'var(--accent)' }}
                  >
                    <span>{guide.heading}</span>
                    <ArrowRight className="h-4 w-4" aria-hidden="true" />
                  </Link>
                ) : null}
              </div>
              <div className="md:col-span-7">
                <Screen id={feature.screen!} sizes="(min-width: 1024px) 560px, calc(100vw - 40px)" />
              </div>
            </section>
          )
        })}

        <section
          aria-labelledby="details-heading"
          className="mx-auto max-w-5xl px-5 py-16 sm:px-8 sm:py-24"
        >
          <h2 id="details-heading" className="section-title">
            Made for a night in
          </h2>
          <div className="mt-12 grid grid-cols-1 gap-x-14 gap-y-12 sm:grid-cols-2">
            {details.map((feature) => (
              <div key={feature.slug}>
                <h3 className="detail-title">{feature.title}</h3>
                <p className="mt-3 leading-relaxed" style={{ color: 'var(--fg-muted)' }}>
                  {feature.summary}
                </p>
              </div>
            ))}
          </div>
        </section>
      </div>

      <section
        id="install"
        aria-labelledby="install-heading"
        className="scroll-mt-20 border-t"
        style={{ borderColor: 'var(--border)' }}
      >
        <div className="mx-auto max-w-5xl px-5 py-16 sm:px-8 sm:py-24">
          <div className="flex flex-wrap items-end justify-between gap-x-8 gap-y-4">
            <h2 id="install-heading" className="section-title">
              Install Jellocal {release.version}
            </h2>
            {latest ? (
              <Link
                to="/changelog"
                className="inline-flex items-center gap-1.5 text-sm font-semibold transition hover:underline"
                style={{ color: 'var(--accent)' }}
              >
                <span>What’s new in {latest.version}</span>
                <ArrowRight className="h-4 w-4" aria-hidden="true" />
              </Link>
            ) : null}
          </div>

          <div className="mt-12 divide-y border-y" style={{ borderColor: 'var(--border)' }}>
            {installMethods.map((method) => {
              const guide = method.guide ? guideBySlug(method.guide) : undefined
              return (
                <div
                  key={method.platform}
                  className="grid grid-cols-1 gap-4 py-9 md:grid-cols-12"
                  style={{ borderColor: 'var(--border)' }}
                >
                  <div className="md:col-span-4">
                    <h3 className="detail-title">{method.platform}</h3>
                    <p className="mt-1 text-sm" style={{ color: 'var(--fg-faint)' }}>
                      {method.label}
                    </p>
                  </div>

                  <div className="md:col-span-8">
                    {method.command ? (
                      <div className="mb-4 max-w-lg">
                        <CopyCommand
                          command={method.command}
                          label={`Copy the ${method.platform} install command`}
                        />
                      </div>
                    ) : null}
                    <div
                      className="prose-copy text-[15px]"
                      dangerouslySetInnerHTML={{ __html: method.html }}
                    />
                    <div className="mt-5 flex flex-wrap items-center gap-x-6 gap-y-3 text-sm font-semibold">
                      {method.download?.file ? (
                        <a href={downloadUrl(method.download.file)} className="ticket">
                          {method.download.label}
                        </a>
                      ) : method.download ? (
                        <a
                          href={downloadUrl()}
                          target="_blank"
                          rel="noopener noreferrer"
                          className="inline-flex items-center gap-1 transition hover:underline"
                          style={{ color: 'var(--accent)' }}
                        >
                          <span>{method.download.label}</span>
                          <ArrowUpRight className="h-3.5 w-3.5" aria-hidden="true" />
                        </a>
                      ) : null}
                      {guide ? (
                        <Link
                          to="/$slug"
                          params={{ slug: guide.slug }}
                          className="inline-flex items-center gap-1 transition hover:underline"
                          style={{ color: 'var(--accent)' }}
                        >
                          <span>The {method.platform} guide</span>
                          <ArrowRight className="h-3.5 w-3.5" aria-hidden="true" />
                        </Link>
                      ) : null}
                    </div>
                  </div>
                </div>
              )
            })}
          </div>

          <p className="mt-6 text-sm" style={{ color: 'var(--fg-muted)' }}>
            Every file is on{' '}
            <a
              href={downloadUrl()}
              target="_blank"
              rel="noopener noreferrer"
              className="underline underline-offset-2"
            >
              GitHub Releases
            </a>
            , with a <code className="font-mono text-[13px]">SHA256SUMS</code> to check it against.
          </p>
        </div>
      </section>

      <section
        id="faq"
        aria-labelledby="faq-heading"
        className="scroll-mt-20 border-t"
        style={{ borderColor: 'var(--border)' }}
      >
        <div className="mx-auto grid max-w-5xl grid-cols-1 gap-10 px-5 py-16 sm:px-8 sm:py-24 lg:grid-cols-12">
          <h2 id="faq-heading" className="section-title lg:col-span-4">
            Questions
          </h2>

          <div className="divide-y lg:col-span-8" style={{ borderColor: 'var(--border)' }}>
            {faqs.map((faq, index) => (
              <details
                key={faq.slug}
                open={index < 3}
                className="group py-5 first:pt-0"
                style={{ borderColor: 'var(--border)' }}
              >
                <summary
                  className="flex cursor-pointer list-none items-center justify-between gap-4 text-left text-base font-semibold [&::-webkit-details-marker]:hidden"
                  style={{ color: 'var(--fg)' }}
                >
                  <span>{faq.question}</span>
                  <ChevronDown
                    className="h-4 w-4 shrink-0 transition-transform duration-150 group-open:rotate-180"
                    style={{ color: 'var(--fg-faint)' }}
                    aria-hidden="true"
                  />
                </summary>
                <div
                  className="prose-copy mt-3 text-[15px]"
                  dangerouslySetInnerHTML={{ __html: faq.html }}
                />
              </details>
            ))}
          </div>
        </div>
      </section>

      <section aria-labelledby="closing-title" className="poster">
        <div className="mx-auto max-w-5xl px-5 py-20 text-center sm:px-8 sm:py-28">
          <h2 id="closing-title" className="poster-title poster-title--closing">
            Pack a season for the trip.
          </h2>
          <p className="poster-lede mx-auto mt-5 max-w-lg text-base leading-relaxed sm:text-lg">
            Install Jellocal, sign in to your Jellyfin server, and download what you’ll want to
            watch on the way.
          </p>
          <div className="mt-9">
            <GetJellocal tone="stock" />
          </div>
        </div>
      </section>
    </>
  )
}
