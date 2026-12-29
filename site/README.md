# Filepad Website (`filepad.cloud.run`)

Landing page and interactive preview for [Filepad](https://github.com/lnreddy-labs/filepad), served as a zero-dependency Node.js 22 app on Google Cloud Run.

## Contents

- `index.html`, `styles.css`, `app.js`, `favicon.svg` — landing page, styles (dark & light preview themes), and interactive 5-file demo
- `assets/fonts/` & `assets/fonts.css` — self-hosted variable latin `.woff2` fonts (`Space Grotesk`, `Inter`, `JetBrains Mono`)
- `server.js` — Node 22 static server with `GET /api/release` (300s cached GitHub Releases proxy with `v0.5.0` fallback), ETag/`?v=` cache busting, and security headers
- `package.json`, `.gcloudignore` — Cloud Run source packaging config

## Run locally

```bash
node server.js
# http://localhost:8080
```

## Deploy to Cloud Run

Deployed to service `filepad` in project `rational-chain-7tpdm` (`asia-southeast1`, Starter Tier, mapped to `https://filepad.cloud.run`):

```bash
CLOUDSDK_CORE_INTERACTIVE_UX_STYLE=OFF gcloud alpha run deploy filepad \
  --project="rational-chain-7tpdm" \
  --source . --no-build --base-image=nodejs22 --run-upload \
  --region=asia-southeast1 --allow-unauthenticated \
  --max=1 --no-cpu-boost \
  --labels=managed-by=antigravity --quiet
```

The existing `filepad.cloud.run` domain mapping stays attached across redeployments.
