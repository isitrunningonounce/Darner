# Offline Store

Darner's local Store displays the Ultimate Edition Upgrade and Vintage Vice City
Pack, product details and an Unlock action. Unlocks are recorded locally and
survive restarts. External networking, Xbox sign-in, checkout, payments and
content downloads are disabled.

For catalogue schemas, product/content record layouts, native hook contracts and
frontend extension guidance, see the [developer API reference](offline-store-api.md).

## Launch and ownership

Set `DARNER_OFFLINE_STORE=1` before starting Darner. Packaged launchers use
`store-series-s.cmd` or `store-series-x.cmd`, which pass `-OfflineStore` to
`bin/launch.ps1`. Activation happens after the launcher's environment cleanup.
For a Windows runtime containing `bin/launch.ps1` with Darner's `-Console`
parameter, prepare the additional Store launchers with:

```sh
python tools/offline-store/package_runtime.py /path/to/runtime
```

The helper configures the Store switch without supplying owned IDs or changing
the runtime's data/cache paths. The Store UI is disabled unless
`DARNER_OFFLINE_STORE` is enabled for the launched process.

Unlocking is performed through the Store's details/confirmation interface.
Effective ownership combines Darner's existing `DARNER_DLC_OWNED` setting with
the purchase ledger. The setting accepts `1`/`all` for all add-ons, or Store IDs
separated by commas or spaces. Unset, `0`, `off`, `false` and `no` declare no
additional ownership; they do not revoke saved Store unlocks.

For example, `DARNER_DLC_OWNED=9PN4LLBR8RCH` declares the Ultimate Edition
Upgrade owned. The Store then shows that item as **Unlocked**. Unlocking the
Vintage Vice City Pack adds its own durable JSON record. Declarations from the
setting are not automatically copied into the ledger. To exercise both Unlock
actions from an unowned state, leave the setting unset and use a ledger without
those products.

The purchase ledger is scoped by title and local user:

```text
<selected-title-profile-data>/darner-store/<user-id>/purchases.json
```

The ledger directory is a sibling of the selected profile's `storage` directory,
outside the shader cache. With the default profile its full path is
`<data>/<title-id>/darner-store/<user-id>/purchases.json`; Darner's other player
profiles use their own selected storage parent. Catalogue cards,
details, owned-product enumeration and durable-licence checks use this shared
ownership state. Associated-product queries list local catalogue products;
entitled-product queries list owned ones. Other Store APIs return their offline
responses.

Unlock persists the record on a worker before showing Unlocked. Writes validate
the schema, title/user identity and product IDs, merge on-disk records under an
exclusive lock, flush a temporary file and replace the JSON atomically. A failed
write does not grant ownership. Records persist independently of catalogue
membership. The reader accepts compatible record-source tags in existing files;
new records always use `local_purchase`.

Saved ownership and the configured ownership declaration are loaded once per
process. Close the game before replacing or removing
the ledger or changing `DARNER_DLC_OWNED`. An item becomes unowned only when it
is absent from both sources. Removing local ownership does not edit the game's
saves; appearance or inventory state already recorded by the game may persist.

Unlock records are self-declared local state. They do not verify Xbox account
purchases or import signed Xbox licences. Product metadata is locally supplied;
it does not represent an official Store service response, payment or installation.

## Catalogue and presentation

- `crates/darner-hle/src/modules/offline_store.xml` supplies the native commerce
  template, including the `offline_addons` category. Rust fills its named Store
  ID tokens once and retains the rendered XML for the native parser.
- `crates/darner-hle/src/modules/offline_store.rs` supplies product metadata,
  SDK-shaped query records, catalogue presentation, details and purchase actions.
- `apps/darner/src/offline_store.rs` integrates native Store entry, XML loading,
  the content model, selection actions and screen lifecycle.
- `crates/darner-gpu/src/overlay/store.rs` draws the catalogue decoration and
  product details.
- `tools/offline-store/package_runtime.py` prepares the Store launchers while
  preserving the runtime's settings and data/cache paths.

### Catalogue data

Catalogue names and descriptions reference these product pages:

- [Ultimate Edition Upgrade](https://www.xbox.com/en-US/games/store/grand-theft-auto-vi-ultimate-edition-upgrade/9PN4LLBR8RCH)
- [Vintage Vice City Pack](https://www.xbox.com/en-US/games/store/grand-theft-auto-vi-vintage-vice-city-pack/9PLVSSH8849X)

These pages are documentation references; Darner does not contact them at
runtime. The catalogue uses the corresponding platform IDs:

| Product | Store ID | Rust constant |
| --- | --- | --- |
| Ultimate Edition Upgrade | `9PN4LLBR8RCH` | `ULTIMATE_STORE_ID` |
| Vintage Vice City Pack | `9PLVSSH8849X` | `VINTAGE_STORE_ID` |

The constants are defined once in the HLE module. The XML uses
`{{ULTIMATE_STORE_ID}}` and `{{VINTAGE_STORE_ID}}` tokens; `xml()` substitutes the
Rust constants once, so SDK query records and native commerce data share the same
IDs. IDs must be distinct, 12-character ASCII alphanumeric values. Invalid IDs
and missing, repeated or unresolved tokens are rejected. The XML is embedded at
compile time, not loaded from a Windows file.

Unlocking an item records ownership of its real platform ID for Darner's local
durable-licence checks. The title can use that result to enable corresponding
content already present in the user's game data. The Store does not grant a
genuine Xbox account licence, verify a prior purchase, or download, install or
supply game assets. Availability of an individual reward remains the title's
responsibility and needs gameplay verification.

The catalogue contains two product cards. Each product has a platform Store ID,
a logical product ID and an action URI. A structural section/header record groups
the cards and is not actionable.

The native catalogue handles card geometry, hit targets and navigation. A sunset
hero follows selection. The native card action opens details; A/Enter confirms
and B/Escape backs out. Native catalogue notifications do not open details.
Details can be closed and reopened without leaving Store.

Native callbacks publish visibility and selection. Painting happens outside the
title UI lock, using owned display strings. Back and teardown hide the hero;
unrelated reference releases cannot hide an active Store screen. Details and
settings have overlay/input priority. Catalogue decoration requires alpha
blending; unsupported outputs use the native page without decoration.

## Native integration

The integration supports executable BLAKE3 identity
`b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93`.
Every native entry and displaced call/branch is verified before any hook is
installed. Store activation on an unsupported image fails startup explicitly.
The feature is opt-in because its native bindings cover this executable image.

Store entry uses availability category 3 in the game's script/UI. Local
availability applies only at the supported Store script sites in program
`0x17ca1d94`, with checked argument counts, mode, request and receiver.
Unrelated availability checks and network connectivity hints use their native
results. Networking, authentication and security calls remain offline.

Two Store creation/refresh call sites use a scoped user-readiness result. The
shared readiness function handles all other callers. This permits local Store
initialization without granting general online availability.

The native XML parser owns its allocations and runs its end-of-input validator.
Acceptance requires complete consumption, a closed document, expected parser
state and all expected category/product identifiers. Completion flags represent
success or failure. Invalid input releases partial records through verified
native destructors, resets the owner and stops repeated incompatible allocations.

The first-page query publishes its pending state before invoking the SDK, so
inline completion can consume the query and publish its result. Success keeps
the completion state; SDK failure sets the native failure result. Both inline
and queued completion paths have regression coverage.

The content model consists of a section/header and separately bound product rows,
with native property identifiers, action data and column values. The native
converter consumes borrowed records synchronously and owns its allocations and
GC barriers. Header validation and complete XML/SDK state guard local content and
post-load readiness. Conversion failure disables local content.

At Store loading site `0x1a0514`, the optional empty service-list operation
reports native completion status 3 when local content is ready. Its list stays
null: catalogue rows come from the local content provider. The completion is
scoped to this Store request, with native timeout settings and unrelated callers
using their standard behavior.

## Logging and validation

Normal Store output covers startup readiness, ownership loading, completed
purchases and actionable failures.

Regression coverage includes activation parsing, XML/category membership, native
script guards, partial cleanup, inline query ordering, loading completion, content
conversion, View/notification separation, overlay lifecycle, purchase failures,
atomic ownership persistence and restart loading. Packaging checks cover Store
switches, post-cleanup activation, both consoles and preservation of settings.
