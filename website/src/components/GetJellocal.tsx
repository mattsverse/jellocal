import { ArrowDown } from 'lucide-react'
import { useEffect, useState } from 'react'
import { downloadUrl, installMethods } from '~/lib/content'

type Os = 'macOS' | 'Windows' | 'Linux' | 'other'

function detectOs(): Os {
  const nav = navigator as Navigator & { userAgentData?: { platform?: string } }
  const platform = nav.userAgentData?.platform || nav.platform || ''
  // Phones and tablets can't run it. An iPad calls itself a Mac, but Macs have no touch screen.
  if (/android|iphone|ipad/i.test(nav.userAgent)) return 'other'
  if (/mac/i.test(platform)) return nav.maxTouchPoints > 1 ? 'other' : 'macOS'
  if (/win/i.test(platform)) return 'Windows'
  if (/linux/i.test(platform)) return 'Linux'
  return 'other'
}

function target(os: Os): { label: string; href: string } {
  const file = installMethods.find((method) => method.platform === os)?.download?.file
  if (file) return { label: `Download for ${os}`, href: downloadUrl(file) }
  // Linux has a package per distribution and architecture, so it goes to the choices.
  if (os === 'Linux') return { label: 'Install on Linux', href: '#install' }
  return { label: 'Get Jellocal', href: '#install' }
}

/**
 * The download button, for the visitor's own computer. Prerendered for macOS, then swapped
 * once the browser says otherwise.
 */
export function GetJellocal({ tone = 'accent' }: { tone?: 'accent' | 'stock' }) {
  const [os, setOs] = useState<Os>('macOS')
  useEffect(() => setOs(detectOs()), [])
  const { label, href } = target(os)
  const inPage = href.startsWith('#')

  return (
    <a href={href} className={`ticket ticket--lg${tone === 'stock' ? ' ticket--stock' : ''}`}>
      <span>{label}</span>
      {inPage ? null : <ArrowDown className="h-4 w-4" aria-hidden="true" />}
    </a>
  )
}
