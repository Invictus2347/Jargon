# Third-party licences

`THIRD-PARTY-NOTICES.txt`, `dependencies.json` and `sbom.cdx.json` are written by
`scripts/inventory-licenses.mjs` from the Cargo and Bun lockfiles. The `*-MIT.txt` files are the
notices for source adapted into this repository. `pinned/` holds licence evidence for dependencies
whose published package omits its licence text: the licence, and where needed the manifest or
source file that states it, copied from the pinned upstream revision recorded in
`pinned/manifest.json`. Nothing under `pinned/` is compiled or shipped.
