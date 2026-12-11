import { changelog, release, site } from 'content-collections'
import { downloadUrl, faqs, features, guides, installMethods } from '~/lib/content'
import { RELEASES_URL, REPO_URL, SITE_URL } from '~/lib/seo'

/** Site-relative Markdown links (`](/page)`) made absolute, for files read outside the site. */
const absoluteLinks = (markdown: string) => markdown.replace(/\]\(\//g, `](${SITE_URL}/`)

/** Spec-compliant /llms.txt index for AI assistants and answer engines (llmstxt.org). */
export function buildLlmsTxt(): string {
  const latestDate = changelog.releases[0]?.date
  return [
    `# ${site.title}`,
    '',
    `> ${site.tagline}. ${site.description}`,
    '',
    `Current stable release: v${release.version}${latestDate ? ` (${latestDate})` : ''}.`,
    'Platforms: macOS (Apple silicon & Intel, signed and notarized universal app), Linux (x86_64 & aarch64, .deb, .rpm, Homebrew), Windows (x86_64).',
    'License: MIT.',
    '',
    '## Pages',
    '',
    `- [Overview & Downloads](${SITE_URL}/): Features, installation instructions, and frequently asked questions.`,
    `- [Changelog](${SITE_URL}/changelog): Release history and notes for every Jellocal version.`,
    ...guides.map((guide) => `- [${guide.heading}](${SITE_URL}/${guide.slug}): ${guide.summary}`),
    '',
    '## Machine-readable documentation',
    '',
    `- [Full documentation (Markdown)](${SITE_URL}/llms-full.txt): Complete self-contained guide with features, install commands, FAQ, and recent release notes.`,
    `- [Home page (Markdown)](${SITE_URL}/index.md): Clean Markdown representation of the main presentation page.`,
    `- [Changelog (Markdown)](${SITE_URL}/changelog.md): Every release's notes as Markdown.`,
    `- [Sitemap](${SITE_URL}/sitemap.xml): Canonical XML sitemap.`,
    '',
    '## Project links',
    '',
    `- [GitHub repository](${REPO_URL}): Source code, issue tracker, and development docs.`,
    `- [Latest release downloads](${RELEASES_URL}): macOS .dmg, Linux .deb/.rpm, Windows archives, and SHA256SUMS.`,
    `- [MIT License](${REPO_URL}/blob/main/LICENSE): Licensing terms.`,
    '',
  ].join('\n')
}

/** Complete, self-contained Markdown documentation for /llms-full.txt and /index.md. */
export function buildFullMarkdown({ includeChangelog = true } = {}): string {
  const latestDate = changelog.releases[0]?.date

  const featureLines = features.flatMap((feature) => [
    `### ${feature.title}`,
    '',
    feature.summary,
    '',
  ])

  const installLines = installMethods.flatMap((method) => [
    `### ${method.platform} (${method.label})`,
    '',
    ...(method.command ? ['```sh', method.command, '```', ''] : []),
    method.content.trim(),
    '',
    ...(method.download ? [`[${method.download.label}](${downloadUrl(method.download.file)})`, ''] : []),
  ])

  const faqLines = faqs.flatMap((faq) => [
    `### ${faq.question}`,
    '',
    absoluteLinks(faq.content.trim()),
    '',
  ])

  // Guides are full pages; one level down here, under "## Guides".
  const guideLines = guides.flatMap((guide) => [
    `### ${guide.heading}`,
    '',
    `${SITE_URL}/${guide.slug}`,
    '',
    absoluteLinks(guide.content.trim()).replace(/^## /gm, '#### '),
    '',
  ])

  const releaseLines = includeChangelog
    ? [
        '## Recent releases',
        '',
        ...changelog.releases.slice(0, 5).flatMap((entry) => [
          `### v${entry.version} (${entry.date})`,
          '',
          entry.markdown,
          '',
        ]),
        `Full changelog: ${SITE_URL}/changelog`,
        '',
      ]
    : [`## Changelog`, '', `See the full release history at ${SITE_URL}/changelog.`, '']

  return [
    `# ${site.title}: ${site.tagline}`,
    '',
    `> ${site.description}`,
    '',
    `- Website: ${SITE_URL}`,
    `- Latest stable version: v${release.version}${latestDate ? ` (${latestDate})` : ''}`,
    `- Source code: ${REPO_URL}`,
    `- Downloads: ${RELEASES_URL}`,
    '- Platforms: macOS (Apple silicon & Intel), Linux (x86_64 & aarch64), Windows (x86_64)',
    '- License: MIT (free and open source)',
    '',
    '## Overview',
    '',
    site.content.trim(),
    '',
    '## Features',
    '',
    ...featureLines,
    '## Installation',
    '',
    ...installLines,
    `All release artifacts and checksums: ${RELEASES_URL}`,
    '',
    '## Frequently Asked Questions',
    '',
    ...faqLines,
    ...(includeChangelog ? ['## Guides', '', ...guideLines] : []),
    ...releaseLines,
  ].join('\n')
}

/** Every release's notes, for /changelog.md. */
export function buildChangelogMarkdown(): string {
  return [
    `# ${site.title} changelog`,
    '',
    `> Release notes for every stable version of ${site.title}. Web page: ${SITE_URL}/changelog`,
    '',
    ...changelog.releases.flatMap((entry) => [
      `## v${entry.version} (${entry.date})`,
      '',
      entry.markdown,
      '',
    ]),
  ].join('\n')
}
