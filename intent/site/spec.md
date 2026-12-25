# Spec: Product site

From: [intent.md](./intent.md). Status: draft for product owner review.

## Requirements
- **S1.** A single page at `https://tongium.github.io/kubehuman/` shows the tagline, what the app does, the README's demo GIF and the Homebrew install commands.
- **S2.** Install commands can be copied with one click.
- **S3.** The page links to the README for details, and to the repo and its releases. It repeats only the pitch, the feature headlines and the install commands.
- **S4.** The page loads nothing from other hosts: no fonts, scripts, analytics or cookies.
- **S5.** It reads well on a phone, and every image has alt text.

## Design
- **Files:** `docs/index.html` (inline CSS, a few lines of JS for S2), `docs/.nojekyll`, images in `docs/images/` (shared with the README). The app icon is copied to `docs/images/icon.png` at 256px, since Pages serves only `docs/`.
- **Hosting:** GitHub Pages, source "Deploy from a branch", `main`, `/docs`. No workflow.
- **Look:** dark, in the app's palette; system font stack. Icons are inline SVG (S4), including the GitHub mark on GitHub links.
- **Sync (S3):** a change to the README's tagline, feature list or install steps updates `docs/index.html` in the same change.

## Out of scope
- Docs pages, a blog, a custom domain, search.
