import { Check, Copy } from 'lucide-react'
import { useState } from 'react'

export function CopyCommand({
  command,
  label = 'Copy command',
}: {
  command: string
  label?: string
}) {
  const [copied, setCopied] = useState(false)

  async function onCopy() {
    try {
      await navigator.clipboard.writeText(command)
      setCopied(true)
      window.setTimeout(() => setCopied(false), 1800)
    } catch {
      // Clipboard API unavailable in restricted contexts; command remains selectable.
    }
  }

  return (
    <div
      className="cmd flex items-center justify-between gap-3 rounded-xl border px-3.5 py-2.5 font-mono text-[13px]"
      style={{
        backgroundColor: 'var(--code-bg)',
        color: 'var(--code-fg)',
        borderColor: 'var(--border)',
      }}
    >
      <code className="min-w-0 overflow-x-auto whitespace-nowrap select-all">
        <span className="mr-2 select-none opacity-45" aria-hidden="true">
          $
        </span>
        {command}
      </code>
      <button
        type="button"
        onClick={onCopy}
        aria-label={copied ? 'Copied' : label}
        className="inline-flex shrink-0 cursor-pointer items-center gap-1.5 rounded-lg border border-white/15 bg-white/8 px-2.5 py-1 text-xs font-medium text-white/90 transition hover:bg-white/15"
      >
        {copied ? (
          <>
            <Check className="h-3.5 w-3.5 text-[#8fb4ff]" aria-hidden="true" />
            <span>Copied</span>
          </>
        ) : (
          <>
            <Copy className="h-3.5 w-3.5" aria-hidden="true" />
            <span>Copy</span>
          </>
        )}
      </button>
    </div>
  )
}
