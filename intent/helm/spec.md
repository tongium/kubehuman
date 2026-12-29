# Spec: Helm releases

From: [intent.md](./intent.md). Status: draft for product owner review. Extends [../spec.md](../spec.md); its secret rules (R6, R7, R16) apply.

## Requirements

### List
- **HE1.** A **Helm** page (ship's wheel icon, ⇧⌘H) comes last in the sidebar's Others section ([B1](../browse/spec.md)), below Custom resources and its pins, with a count of releases. View only.
- **HE2.** One row per release in the namespace scope (R13), at its latest revision: name, status, namespace (when more than one), chart and version, and when it was updated. The filter matches the release or chart name.

  | Status | Colour |
  |---|---|
  | deployed | green |
  | pending-install, pending-upgrade, pending-rollback, uninstalling | amber |
  | failed | red |
  | others | neutral |

- **HE3.** Releases come from the snapshot's Secrets (R15), so nothing more is read from the cluster. They wait for "Load all secrets" like Secrets do (R16), and a 403 on Secrets shows as "No access".
- **HE4.** A release that can't be read stays in the list and says so. The others still work.

### Detail
- **HE5.** The **Chart** tab shows:
  - Release: status, revision, updated, description.
  - Chart: name, version, app version, description, type, home, deprecated.
  - Dependencies: name, version, repository.
- **HE6.** The **Values** tab has two blocks, as YAML:
  - **User-supplied:** what was passed to Helm (`helm get values`).
  - **All values:** the chart's defaults with the user's on top (`helm get values --all`).
- **HE7.** Both blocks are **masked**, with Reveal and Copy (without revealing) icon buttons, like a Secret's key (R6, R7). They mask again when another release, page or context is shown. Copies use the concealed clipboard. Revealed text has YAML colours. An empty block says "None".

## Design
- **Source:** Secrets of type `helm.sh/release.v1`, named `sh.helm.release.v1.<release>.v<revision>`. The `release` key is base64 of gzipped JSON.
- **Decode** (`kh-core::helm`): on the background executor, only while the page is open, and only each release's latest revision. Unit-tested.
  - Templates, the manifest, hooks and notes are skipped while parsing. They can hold secrets too.
  - Unpacked size is limited to 64 MiB.
  - Values are kept as `SecretValue`. The unpacked JSON and the parsed values are zeroized after use. Not zeroized: small copies inside the JSON and YAML libraries ([concern 6](../spec.md)).
- **UI** (`kubehuman::helm`): decoded releases are dropped when the page is left.

## Out of scope
- Install, upgrade, rollback and uninstall. Older revisions, the manifest and notes.
- Releases stored in ConfigMaps or SQL, and Helm 2.
- Newer chart versions in a repository.
