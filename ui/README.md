# Interface

The Pombo-Correio app: Svelte 5 here, in `src/`, and the Tauri bridge to the
network code in `src-tauri/`.

```sh
npm install
npm run app        # development
npm run app:build  # release build
npm test           # interface logic
npm run check      # types
```

Always build with these commands, not with `cargo`: see
[COMO_CORRER.md](../COMO_CORRER.md).
