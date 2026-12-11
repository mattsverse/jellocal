export function BrandMark({ className = 'h-7 w-7' }: { className?: string }) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="100 100 824 824"
      className={className}
      aria-hidden="true"
    >
      <rect x="100" y="100" width="824" height="824" rx="185" fill="#151830" />
      <path
        d="M272 520 C272 360 384 268 512 268 C640 268 752 360 752 520
           C712 500 672 540 632 520 C592 500 552 540 512 520
           C472 500 432 540 392 520 C352 500 312 540 272 520 Z"
        fill="#8fb4ff"
      />
      <path
        d="M380 360 C400 320 440 300 480 296"
        fill="none"
        stroke="#ffffff"
        strokeOpacity="0.45"
        strokeWidth="22"
        strokeLinecap="round"
      />
      <g fill="none" stroke="#a98bff" strokeWidth="30" strokeLinecap="round">
        <path d="M352 560 C332 610 372 650 352 700 C336 740 360 770 352 800" />
        <path d="M512 560 C492 620 532 670 512 730 C498 770 520 790 512 820" />
        <path d="M672 560 C652 610 692 650 672 700 C656 740 680 770 672 800" />
      </g>
    </svg>
  )
}
