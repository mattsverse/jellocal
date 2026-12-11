# Jellocal website (`jellocal.com`)

Presentation site for [Jellocal](https://github.com/mattsverse/jellocal), built with
[TanStack Start](https://tanstack.com/start), [Content Collections](https://www.content-collections.dev),
Tailwind CSS v4, and deployed to Cloudflare Workers.

## Local development

```bash
cd website
bun install
bun run dev
```

Useful scripts:

- `bun run check` — builds content collections and runs `tsc --noEmit`
- `bun run build` — builds the client bundle, Cloudflare Worker SSR bundle, and prerenders static HTML & feeds
- `bun run preview` — serves the built Worker locally with Vite + Cloudflare runtime
- `bun run deploy` — builds and deploys to Cloudflare Workers (`jellocal.com`)
- `bash scripts/assets.sh` — regenerates `public/` favicons, app icons, and `og.png` using `resvg`
- `python3 scripts/screenshots.py` — captures real dark and light headless screenshots of Jellocal via Rune's `--snap` CLI into `public/screens/`

## Content

All copy lives in `content/` and is compiled at build time via `content-collections.ts`:

- `content/site.md` — site metadata, hero copy, and overview
- `content/features/*.md` — feature cards
- `content/install/*.md` — installation methods
- `content/faq/*.md` — FAQ entries (also emitted as `FAQPage` JSON-LD and included in `llms-full.txt`)
- `../.release-please-manifest.json` & `../CHANGELOG.md` — current stable version and `/changelog`

## SEO & AEO

- Prerendered static HTML for `/` and `/changelog` with canonical links, Open Graph, Twitter cards, and `1200×630` `og.png`.
- Structured JSON-LD (`WebSite`, `SoftwareApplication` with `featureList`, `FAQPage`, `BreadcrumbList`).
- Machine-readable endpoints: `/sitemap.xml`, `/llms.txt`, `/llms-full.txt`, `/index.md`, advertised via HTML `<link>` tags and HTTP `Link` headers.
- Dynamic `/robots.txt` + `public/_headers` (`X-Robots-Tag: noindex, nofollow, noarchive` on `*.workers.dev`) so preview deployments are never indexed while `jellocal.com` welcomes search and AI answer engines.

## CI/CD setup

Two GitHub Actions workflows handle deployments:

- `.github/workflows/website-preview.yml` — runs typecheck + build on PRs touching `website/`, `CHANGELOG.md`, or `.release-please-manifest.json`, uploads a preview Worker version with alias `pr-<number>`, and posts/updates a sticky PR comment with the preview URL.
- `.github/workflows/website-deploy.yml` — deploys to `jellocal.com` on stable published GitHub releases, on pushes to `main` touching `website/**`, or via manual `workflow_dispatch`.

Required repository secrets:

- `CLOUDFLARE_API_TOKEN` — Cloudflare API token with **Workers Scripts: Edit** (and Zone/Custom Domains access for `jellocal.com` on first deploy)
- `CLOUDFLARE_ACCOUNT_ID` — Cloudflare account ID
