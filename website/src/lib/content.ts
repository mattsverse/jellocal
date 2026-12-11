import { allFaqs, allFeatures, allGuides, allInstallMethods, release } from 'content-collections'
import { RELEASES_URL, REPO_URL } from '~/lib/seo'

const byOrder = <T extends { order: number }>(items: ReadonlyArray<T>) =>
  [...items].sort((a, b) => a.order - b.order)

export const features = byOrder(allFeatures)
export const faqs = byOrder(allFaqs)
export const installMethods = byOrder(allInstallMethods)
export const guides = byOrder(allGuides)

/** A release file for the version the site offers, or with no file the release page. */
export function downloadUrl(file?: string): string {
  if (!file) return RELEASES_URL
  const name = file.replaceAll('{version}', release.version)
  return `${REPO_URL}/releases/download/v${release.version}/${name}`
}

export const guideBySlug = (slug: string) => guides.find((guide) => guide.slug === slug)
