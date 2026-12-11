import { allFaqs, allFeatures, changelog, release, site } from 'content-collections'

export const SITE_URL = 'https://jellocal.com'
export const REPO_URL = 'https://github.com/mattsverse/jellocal'
export const RELEASES_URL = `${REPO_URL}/releases/latest`
export const AUTHOR_URL = 'https://github.com/mattsverse'
export const OG_IMAGE = {
  url: `${SITE_URL}/og.png`,
  width: 1200,
  height: 630,
  alt: 'Jellocal: watch your Jellyfin library, even offline. Free for macOS, Linux and Windows, next to the app showing a film library.',
}

export function absoluteUrl(path: string) {
  return new URL(path, SITE_URL).toString()
}

type PageSeo = {
  title: string
  description: string
  path: string
  /** This page as Markdown, for agents; omitted when the page has no Markdown twin. */
  markdownPath?: string
}

/** Title, description, canonical, Open Graph, Twitter card and Markdown alternate links. */
export function pageSeo({ title, description, path, markdownPath }: PageSeo) {
  const url = absoluteUrl(path)
  return {
    meta: [
      { title },
      { name: 'description', content: description },
      { name: 'keywords', content: site.keywords.join(', ') },
      {
        name: 'robots',
        content: 'index, follow, max-image-preview:large, max-snippet:-1, max-video-preview:-1',
      },
      { property: 'og:type', content: 'website' },
      { property: 'og:site_name', content: site.title },
      { property: 'og:locale', content: 'en_US' },
      { property: 'og:url', content: url },
      { property: 'og:title', content: title },
      { property: 'og:description', content: description },
      { property: 'og:image', content: OG_IMAGE.url },
      { property: 'og:image:type', content: 'image/png' },
      { property: 'og:image:width', content: String(OG_IMAGE.width) },
      { property: 'og:image:height', content: String(OG_IMAGE.height) },
      { property: 'og:image:alt', content: OG_IMAGE.alt },
      { name: 'twitter:card', content: 'summary_large_image' },
      { name: 'twitter:title', content: title },
      { name: 'twitter:description', content: description },
      { name: 'twitter:image', content: OG_IMAGE.url },
      { name: 'twitter:image:alt', content: OG_IMAGE.alt },
    ],
    links: [
      { rel: 'canonical', href: url },
      ...(markdownPath
        ? [{ rel: 'alternate', type: 'text/markdown', href: absoluteUrl(markdownPath), title: `${title}, as Markdown` }]
        : []),
      {
        rel: 'describedby',
        type: 'text/plain',
        href: absoluteUrl('/llms.txt'),
        title: 'Jellocal LLMs.txt',
      },
    ],
  }
}

/** A JSON-LD <script> for a route's head(), escaped so its text can't close the tag. */
export function jsonLd(data: Record<string, unknown>) {
  return {
    type: 'application/ld+json',
    children: JSON.stringify({ '@context': 'https://schema.org', ...data }).replace(/</g, '\\u003c'),
  }
}

const authorEntity = {
  '@type': 'Person',
  '@id': `${SITE_URL}/#author`,
  name: 'Matteo Gassend',
  url: AUTHOR_URL,
}

export const websiteLd = () =>
  jsonLd({
    '@type': 'WebSite',
    '@id': `${SITE_URL}/#website`,
    url: SITE_URL,
    name: site.title,
    alternateName: 'Jellocal Desktop Jellyfin Client',
    description: site.description,
    inLanguage: 'en',
    publisher: authorEntity,
  })

export const softwareLd = () => {
  const latestDate = changelog.releases[0]?.date
  const featureList = [...allFeatures]
    .sort((a, b) => a.order - b.order)
    .map((feature) => `${feature.title}: ${feature.summary}`)

  return jsonLd({
    '@type': 'SoftwareApplication',
    '@id': `${SITE_URL}/#software`,
    name: site.title,
    alternateName: 'Jellocal Jellyfin Desktop Client',
    description: site.description,
    url: SITE_URL,
    image: absoluteUrl('/icon-512.png'),
    screenshot: [
      absoluteUrl('/screens/library-dark.webp'),
      absoluteUrl('/screens/detail-dark.webp'),
      absoluteUrl('/screens/offline-dark.webp'),
    ],
    applicationCategory: 'MultimediaApplication',
    applicationSubCategory: 'Media Player',
    operatingSystem: 'macOS, Linux, Windows',
    softwareVersion: release.version,
    ...(latestDate ? { dateModified: latestDate } : {}),
    softwareRequirements: 'Jellyfin media server with Quick Connect enabled',
    downloadUrl: RELEASES_URL,
    installUrl: `${SITE_URL}/#install`,
    releaseNotes: `${SITE_URL}/changelog`,
    license: `${REPO_URL}/blob/main/LICENSE`,
    isAccessibleForFree: true,
    featureList,
    author: authorEntity,
    sameAs: [REPO_URL],
    keywords: site.keywords.join(', '),
    offers: { '@type': 'Offer', price: '0', priceCurrency: 'USD' },
  })
}

export const faqLd = () =>
  jsonLd({
    '@type': 'FAQPage',
    '@id': `${SITE_URL}/#faq`,
    mainEntity: [...allFaqs]
      .sort((a, b) => a.order - b.order)
      .map((faq) => ({
        '@type': 'Question',
        name: faq.question,
        acceptedAnswer: { '@type': 'Answer', text: faq.text },
      })),
  })

export function breadcrumbLd(items: Array<{ name: string; path: string }>) {
  return jsonLd({
    '@type': 'BreadcrumbList',
    itemListElement: items.map((item, index) => ({
      '@type': 'ListItem',
      position: index + 1,
      name: item.name,
      item: absoluteUrl(item.path),
    })),
  })
}

/** A guide, as an article about Jellocal (the SoftwareApplication on the home page). */
export function articleLd(guide: {
  heading: string
  description: string
  slug: string
  updated: string
}) {
  const url = absoluteUrl(`/${guide.slug}`)
  return jsonLd({
    '@type': 'TechArticle',
    '@id': `${url}#article`,
    headline: guide.heading,
    description: guide.description,
    url,
    mainEntityOfPage: url,
    dateModified: guide.updated,
    inLanguage: 'en',
    image: OG_IMAGE.url,
    author: authorEntity,
    publisher: authorEntity,
    isPartOf: { '@id': `${SITE_URL}/#website` },
    about: { '@id': `${SITE_URL}/#software` },
  })
}
