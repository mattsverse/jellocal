export type ScreenId = 'library' | 'detail' | 'offline'

const ALT: Record<ScreenId, string> = {
  library:
    'Jellocal showing a Movies library of 12 films with sort and filter controls; four carry a downloaded badge.',
  detail:
    'Jellocal showing the film Sintel with its backdrop, rating and a Resume from 8:40 button over a progress bar.',
  offline:
    'Jellocal’s Downloads screen with no connection: the status reads Offline and four downloaded films are ready to play.',
}

/**
 * An app screenshot, letterboxed like a film. The site always shows the dark app: it sits
 * between black bars in either theme.
 */
export function Screen({
  id,
  sizes,
  priority = false,
}: {
  id: ScreenId
  /** How wide the screenshot is drawn, for picking the 1160px or 2320px copy. */
  sizes: string
  priority?: boolean
}) {
  return (
    <div className="screen">
      <img
        src={`/screens/${id}-dark-1160.webp`}
        srcSet={`/screens/${id}-dark-1160.webp 1160w, /screens/${id}-dark.webp 2320w`}
        sizes={sizes}
        alt={ALT[id]}
        width={2320}
        height={1480}
        decoding="async"
        loading={priority ? 'eager' : 'lazy'}
        fetchPriority={priority ? 'high' : 'auto'}
        className="block aspect-[1160/740] h-auto w-full"
      />
    </div>
  )
}
