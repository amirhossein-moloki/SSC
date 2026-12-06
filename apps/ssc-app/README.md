# ssc-app

Desktop application (Tauri 2). One binary, two roles (Host / Viewer).
Role UI per `SPEC.md` §9; networking at M3, full product UI at M6.

## Layout

- `src/main.rs` — Tauri commands (`start_preview`, `stop_preview`, `preview_stats`)
  and the `ssc://` custom protocol that serves the latest JPEG preview frame.
- `ui/` — plain HTML + TypeScript frontend (`index.html`, `main.ts` → `main.js`).
  Tauri embeds this directory at compile time (`build.frontendDist`).
- `tauri.conf.json` — window + app config.

## Run (development)

```bash
# 1. Compile the frontend (TypeScript only, no bundler)
cd apps/ssc-app/ui
npm install        # first time (creates node_modules; not committed)
npm run build      # tsc → main.js (committed)

# 2. Build and run the app
cd /d/project/ssc   # (Windows path; use your checkout root)
cargo run -p ssc-app
```

`tauri.conf.json` has no `devUrl`, so `cargo run` serves the embedded `ui/` assets;
a rebuild is required after frontend changes. Bundling/installers arrive at M7.
