# Offline Store: developer API and native integration

This reference describes the local catalogue, native commerce bindings, content
provider, details interface and durable ownership implemented in Darner. For launch instructions, see [Offline Store](offline-store.md).

The integration provides a local Store service and presentation for the Ultimate
Edition Upgrade and Vintage Vice City Pack using their real platform Store IDs.
An Unlock records local durable ownership, combined with Darner's existing
`DARNER_DLC_OWNED` declaration. The title can enable content already present in
the user's game data when its licence check succeeds. This does not create an
Xbox account licence, install content or supply game assets. Reward availability
and how the title saves its own state remain title behavior.

Reference map: [architecture](#architecture-and-source-map),
[identifiers](#identity-model), [commerce XML](#embedded-commerce-xml),
[XStore ABI](#xstore-product-query-service),
[content records](#storefront-content-provider),
[native interception](#native-interception-inventory),
[ownership](#persistent-ownership-and-licence-behavior), and
[extension guide](#developing-another-catalogue-or-storefront).

## Reading the contracts

**Implemented** below means a contract encoded in the Rust implementation and
its tests. **Observed** means a native/script behavior established by tracing or
static analysis of the supported image. **Unresolved** marks a field, spelling,
or behavior for which no complete contract is established. Recognizing an XML
name does not establish every permitted value or combination.

Native addresses are **image-relative RVAs**, added to the mapped title base.
Script PCs are **offsets in a script program**, not executable RVAs. Object
offsets are relative to the named object. These three coordinate systems must
not be mixed.

The executable identity passed to `install()` is the loader's original
**BLAKE3** identity:

~~~text
b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93
~~~

It is not a SHA-256 or the hash of darner.exe. Image identity, displaced
instructions and relevant function entries are checked before hooks are
installed. An unsupported image with Store enabled fails startup. A new title
image requires new verification of these bindings.

## Architecture and source map

There are three independent catalogue representations. All three must agree:

1. **Commerce XML:** categories, logical products, visibility and platform IDs.
2. **XStore product records:** platform IDs, descriptions, prices and ownership.
3. **Storefront content rows:** section layout, display strings and actions.

A successful XML parse and SDK query do not themselves create visible cards.

| Source | Responsibility |
| --- | --- |
| [Application adapter](../apps/darner/src/offline_store.rs) | Exact-image hook installation; script guards; native XML parser; content-row conversion; screen lifecycle and ID-based actions |
| [Local service](../crates/darner-hle/src/modules/offline_store.rs) | `ProductSpec` registry; XML token rendering; associated/entitled queries; product ABI; details state machine and purchase worker |
| [Commerce template](../crates/darner-hle/src/modules/offline_store.xml) | Embedded category/product definitions |
| [XStore adapter](../crates/darner-hle/src/modules/xstore.rs) | Interface dispatch, licence queries and durable JSON ledger |
| [Async provider](../crates/darner-hle/src/modules/xasync.rs) | Async-block results, identity checking and callback queues |
| [Store painter](../crates/darner-gpu/src/overlay/store.rs) | Catalogue decoration and details/confirmation/Saving presentation |
| [Overlay compositor](../crates/darner-gpu/src/overlay.rs) | Independent catalogue/modal slots, cached painting and composition |
| [Input bridge](../crates/darner-hle/src/settings/menu.rs) | Details input priority and bounded release swallowing |
| [Startup](../apps/darner/src/run.rs) | Configure title/user ownership, then install hooks before title execution |
| [Runtime packager](../tools/offline-store/package_runtime.py) | Store switch and Series S/X launchers |

~~~mermaid
sequenceDiagram
    participant UI as Native Store script/UI
    participant A as Application adapter
    participant C as XML/XStore catalogue
    participant H as Rust content/details service
    participant L as Purchase ledger
    UI->>A: Scoped Store entry
    A->>C: Parse embedded commerce XML
    UI->>C: Associated products + consumables query
    C-->>UI: Durable records + successful empty consumables
    UI->>A: Content state/count/row
    A->>H: Read product registry
    A-->>UI: Native-converted section and cards
    UI->>A: View selected content ID
    A->>H: Queue details
    H->>H: Input poll presents details + confirmation
    H->>L: Worker validates and atomically saves Unlock
    L-->>H: Commit result
    H-->>UI: Owned presentation; licence requery reads same ledger
~~~

No HTTP server, HTML response, DNS request or live Store backend is involved.

## Identity model

Treat each identifier namespace separately.

| Identifier | Example | Meaning |
| --- | --- | --- |
| Platform Store ID | `9PN4LLBR8RCH` | XStore `store_id` and ledger key |
| Logical commerce ID | `local_ultimate_upgrade` | XML `Product/@id` and action `buyCommerce` target |
| Commerce category ID | `offline_addons` | XML category and product membership |
| Content ID | `LOCALSTORE000002` | Exactly 16 bytes, used for card lookup/actions; not a platform ID |
| Content root | `0xf10e895c` | Storefront provider root |
| Content group/row | `misc` → `0xe7c56e9c` | UI section grouping, not an XML category |
| Script program | `0x17ca1d94` | Program containing the guarded Store call sites |
| Title ID / XUID | Manifest title ID / local user ID | Ledger namespace and identity validation |

The header ID is `LOCALSTORE000000`. The two product IDs are
`LOCALSTORE000002` and `LOCALSTORE000003`. These are 16-byte arrays, without
a seventeenth NUL byte. Their names do not imply a standard GUID encoding.

`identifier()` computes a wrapping, ASCII-lowercased Jenkins one-at-a-time
hash (JOAAT). XML logical IDs and content property/type names use this mapping.
A hash match alone does not prove an original textual spelling. Platform IDs
remain strings; they must not be replaced with the hash of the logical ID.

## Product registry

`ProductSpec` is the shared Rust description used for SDK records, content
cards, details and purchase allowlisting.

| Field | Contract |
| --- | --- |
| `store_id: &'static CStr` | Platform/ledger ID; shared constants are `ULTIMATE_STORE_ID` and `VINTAGE_STORE_ID` |
| `title: &'static CStr` | UTF-8, NUL-terminated SDK/card title |
| `description: &'static CStr` | SDK/card/details description |
| `logical_id: &'static str` | Matches XML product ID and URI's logical target |
| `uri: &'static CStr` | Title-local action URI, described below |
| `guid: [u8; 16]` | Unique content/action registry key |
| `column: &'static CStr` | Decimal column string parsed by the native converter |

`PRODUCT_COUNT` is 2. The XML has three records including its category, SDK
durable enumeration has two products, and the content provider has three records
including its header. Counts and identifiers are validated together.

Use stable platform IDs for durable ownership. Titles and descriptions may
change without changing ledger keys. Removing a product from the catalogue
does not delete its stored ownership record.

## Embedded commerce XML

The template is compiled into the HLE module with `include_str!`. It is not
read from an external Windows XML file. `xml()` renders it once into a
process-lifetime `String`.

The supported core document is:

~~~xml
<RageCommerceData>
  <Categories>
    <Category id="offline_addons">
      <Name>The Collection</Name>
    </Category>
  </Categories>
  <Products>
    <Product id="local_ultimate_upgrade"
             platformProductId="{{ULTIMATE_STORE_ID}}"
             displayVirtual="true">
      <Name>Ultimate Edition Upgrade</Name>
      <CatMemberships><CatMembership id="offline_addons"/></CatMemberships>
    </Product>
    <Product id="local_vintage_pack"
             platformProductId="{{VINTAGE_STORE_ID}}"
             displayVirtual="true">
      <Name>Vintage Vice City Pack</Name>
      <CatMemberships><CatMembership id="offline_addons"/></CatMemberships>
    </Product>
  </Products>
</RageCommerceData>
~~~

`render_xml()` requires distinct IDs of exactly 12 ASCII alphanumeric
characters, exactly one occurrence of each named token, and no unresolved
`{{...}}` tokens. The registry and XML therefore share one definition of
each platform ID. A developer adding more products must extend the token
renderer as well as the registry; arbitrary tokens are not automatically
discovered.

### Core schema and visibility

| XML element/attribute | Meaning and consumer |
| --- | --- |
| `RageCommerceData` | Root document; recognized hash `0xbd7370a0` |
| `Categories / Category` | Category container and category record |
| `Category/@id` | Logical category identifier, stored hashed |
| `Products / Product` | Product container and product record |
| `Product/@id` | Logical product identifier, stored hashed |
| `Product/@platformProductId` | Literal SDK `store_id` join key; not `inAppOfferToken` |
| `Name` | Item display-name text for both categories and products |
| `CatMemberships / CatMembership/@id` | Product's category links; must identify the intended category |
| `displayVirtual` | Product visibility bit enabling an ordinary unowned card; does not grant ownership |

Native visibility also considers release time, dependency flags, exclusion
flags and category membership. At product `+0x118`, flag `0x01`
marks an SDK catalogue match and flag `0x02` is `displayVirtual`.
A catalogue match is not an ownership flag. The converted SDK record's
in-collection flag is separate.

The observed common item constructor initializes common flags at `+0x88`
with low bits `3`; visibility requires those low two bits and clear
`0x0c` exclusion bits. The product constructor leaves release time zero.
The minimal XML does not exercise dependencies or future release handling.
The observed identifier parser rejects identifiers of 256 bytes or more.

### Additional recognized schema

These names are identified in the native parser. They are **not a complete XSD**
and are not all exercised by the shipped catalogue.

| Name | Recognized hash | Established use / limit |
| --- | --- | --- |
| `comingSoon` | `0x2e299fcf` | Optional product attribute; full behavior/value contract unresolved |
| `releaseTime` | `0x19482a71` | Release-time attribute; visibility compares against current time; wire format/units not established here |
| `consumableId` | `0x0137bba9` | Optional product string; no local consumable implementation |
| `LegalTitle / LegalText` | `0xaf3d6f0b / 0x911eea83` | Optional text children |
| `Dependencies / Dependency` | `0x3c6f8844 / 0xf68a1868` | ID-relation list; full evaluation contract unresolved |
| `Exclusions / Exclusion` | `0x72039cc8 / 0x8c07fc68` | Exclusion ID list |
| `PriorityTags / PriorityTag` | `0x8bc63174 / 0xebedcaa0` | Named priority entries |
| `priority` | `0x1470edc0` | Integer on `PriorityTag`; not established as a `Category` attribute |
| `SubscriptionDependencies / SubscriptionDependency` | `0x2c033183 / 0xb4643367` | Subscription relation list; no local subscription service |
| `IncludedIn` | `0x57079e61` | Relation entry; enclosing element unresolved |

Use the core subset for new cards until additional fields have their own
parser, visibility and gameplay validation.

### Native XML ownership and completion

The commerce-manager pointer lives at image `+0xaad5e10`. Its XML owner
is `manager + 8`; the embedded parser is `owner + 0x48`. The owner's
parser vtable must be image `+0x655d940`.

The replacement loader calls native reset, attach, parse and end-of-input
validation. It accepts a catalogue only if:

- The parser consumes every rendered XML byte.
- Tokenizer state is `0x15` and commerce parser state is `0`.
- Record count is `PRODUCT_COUNT + 1`.
- The category hash and every expected logical-product hash are present.

Relative to the **XML owner**, the record vector is `+8`, its u16 count
is `+0x10`, load state is `+0x2b0` and completion flags are `+0x2b1`.
Success clears state to zero and sets flag `0x02`; error sets `0x04`.
The commerce parser's state is at `parser + 0x208` and its unfinished item
pointer at `parser + 0x218`.

Native code owns all parser allocations. Failure resets completed records and
deletes an unfinished record only when its vtable and deleting destructor match
a known native category/product type. The verified pairs are
`0x655d2a0 → 0x3ec2000` and `0x655d980 → 0x3ec1e10`. An unsafe-to-classify
partial object is not handed to an invented destructor. A process-level failure
latch prevents repeated incompatible parsing/allocation.

## XStore product-query service

The adapter exposes a title-specific object/interface table. Method offsets
below are offsets **within its x64 vtable**, not RVAs or exported function
ordinals. They correspond to the implementation in `xstore.rs`; this is
not a claim to implement all Microsoft XStore APIs.

The provider GUID is `0dd112ac-7c24-448c-b92b-3960fb5bd30c`.
The requested interface is `b09d803c-2414-4a05-82c6-66dfdc9e9a44`;
the durable-licensing extension is
`2d42fea5-e71d-4b76-97cd-c50afbb3ae5d`. Both bind to the adapter's
`OBJECT` through `INTERFACES`; the extended table includes durable slots
`0x238/0x240`.

| Vtable offset | Operation | Local behavior |
| --- | --- | --- |
| `0x18 / 0x20` | Create / close context | Fixed process-lifetime context; close owns no resources |
| `0x28 / 0x30` | Associated products Begin / result | Armed local Store returns catalogue query handle; otherwise offline failure |
| `0x48 / 0x50` | Entitled products Begin / result | Armed Store returns owned-catalogue query; otherwise successful empty query |
| `0x78` | Enumerate products | Synchronous callbacks over matching local records |
| `0x80` | Has more pages | False |
| `0x88 / 0x90 / 0x98` | Next page / result / close query | No next page; Begin completes with `E_ILLEGAL_METHOD_CALL`; close is resource-free |
| `0xa0 / 0xa8 / 0xb0 / 0xb8` | Package licence Begin / result / validity / close | Only the title's own installed package is valid |
| `0xe0 / 0xe8` | Game licence Begin / result | Full active base-game licence; separate from local add-on ownership |
| `0x108 / 0x110` | Consumable balance Begin / result | Offline error |
| `0x118` | Consumable fulfillment | Offline error |
| `0x128–0x150` | Collection/purchase user-ID requests and result helpers | Offline error/status; no account identity exchange |
| `0x188` | Purchase UI | Offline error; does not call the local purchase worker |
| `0x1a8` | Redeem UI | Offline error |
| `0x1b8–0x200` | Updates / package installation and result helpers | Offline errors; no downloads |
| `0x208` | Resolve Store ID to installed package | Only the title's own Store ID maps to its package; other IDs return `NO_PACKAGE` |
| `0x210–0x228` | Licence-change registration/unregistration | Tokens accepted; no dynamic notifications delivered |
| `0x238 / 0x240` | Durable licence Begin / result | Validity determined by loaded title/user ledger |
| `0x258` | Product-page UI | Offline error |

Unimplemented vtable slots remain `missing::<N>`; adding a new catalogue
does not implement products-by-ID, subscriptions, package installation or
platform UI.

An unowned durable request completes successfully with the invalid-licence
sentinel; `is_license_valid()` then returns false. It is not represented as a
failed network request. The base-game licence is a separate 104-byte
`GameLicense` with an active `<base Store ID>/0010` SKU, false trial/disc flags,
zero trial counters and zero expiry. Add-on Unlock does not change that record.

Associated/entitled `per_page == 0` returns `E_INVALIDARG`. A kind mask
containing Durable (`0x02`) selects products; other masks return a successful
empty query. The title's initial engine mask `0x1c` converts to SDK `0x0e`
(Durable/Game/Pass); its second SDK query requests Consumable (`0x01`).
The local provider supplies durable records for the first and zero consumables
for the second. Both queries require valid async result handles.

A nonzero page-size argument is accepted but does not truncate the current
catalogue; enumeration returns all matching local products. Extending the
catalogue to require multiple pages needs an explicit paging implementation.

Query handles are addresses of distinct immutable process-lifetime sentinels:
catalogue, owned-only and empty. They have no cursor, heap allocation or
deallocation. Enumeration filters owned-only records through the same `owns()`
used by licence requests. A null callback is invalid even for a local empty
handle. Callback false stops enumeration successfully. Unrecognized handles
fall back to the adapter's default behavior.

The context handle does not establish a separate authenticated account. Ledger
identity comes from the configured title and the runtime's local XUID, not the
user pointer passed to context creation.

The exact callback ABI is:

~~~rust
extern "system" fn(product: *const Product, context: *mut c_void) -> bool
~~~

**Product comes first.** Each product record is valid only until that callback
returns; its referenced strings are static. Do not retain the stack record.

### SDK record fields

The x64 `Product` layout is `0xd0` bytes; `Price` is `0x58` bytes.
These records are supplied as structured callback arguments, not serialized
JSON or an HTTP payload.

| Product offset | Field | Supplied value / meaning |
| --- | --- | --- |
| `0x00` | `store_id` | NUL-terminated platform/ledger ID |
| `0x08 / 0x10` | `title / description` | Registry strings |
| `0x18` | `language` | `en-US` |
| `0x20` | `offer_token` | Empty; not the commerce join key |
| `0x28` | `link_uri` | Empty; native content has its own action URI |
| `0x30` | `kind` | `u32 2`, Durable |
| `0x38` | `price` | Embedded Price record |
| `0x90` | `digital_download` | False |
| `0x91` | `in_collection` | Current ledger ownership |
| `0x94 / 0x98` | Keyword count / pointer | Zero / null |
| `0xa0 / 0xa8` | SKU count / pointer | Zero / null |
| `0xb0 / 0xb8` | Image count / pointer | Zero / null |
| `0xc0 / 0xc8` | Video count / pointer | Zero / null |

| Price offset | Field | Supplied value / meaning |
| --- | --- | --- |
| `0x00 / 0x04 / 0x08` | Base / current / recurrence price | `f32` values, all zero |
| `0x10` | Currency-code pointer | Nonempty `USD`; native price formatting consumes it |
| `0x18 / 0x28 / 0x38` | Formatted base / current / recurrence | Three inline 16-byte buffers; first two `$0.00` plus zeros, recurrence empty |
| `0x48` | On-sale boolean | False |
| `0x50` | Sale-end value | `i64 0`; no local sale schedule |

Native conversion falls back to product-level price when no first-SKU
availability exists. These fields let the title parse the local catalogue;
the local details interface labels the action Unlock, not a charged checkout.
A nonzero price would require an explicit local policy and presentation change;
it would not create payment processing.

### Async results and inline completion

`AsyncBlock` is the shared `repr(C)` structure: queue pointer +0,
caller context +8, completion callback +0x10, then four internal pointer-sized
words at +0x18 (56 bytes total on x64). Its internal area belongs to XAsync;
the catalogue does not install ad-hoc status pointers there.

`xasync::finished_with()` publishes result bytes under a result-shape identity.
Begin's scheduling HRESULT and the eventual async status are distinct. Use the
matching result getter/identity; do not interpret successful scheduling as proof
of product enumeration.

Completion can execute **inside Begin** on an immediate completion queue. The
native first-page QueryTask at image `+0x3db97f0` uses selector `task+0x1c4`:
`0` selects first-page result, `1` a continuation, `-1` an inactive/completed
selector. The exact-image adapter sets selector 0 **before** its SDK call and
does not overwrite completion's state after return. Begin failure restores -1
on the native error path.

The bounded instruction replacement at `+0x3db9877` spans 21 bytes, retains
SDK wrapper `+0x55e10b0` and error target `+0x3db98f9`, and uses the
verified error stub for the selector reset. This is a title-consumer ordering
contract, not a change to global XAsync scheduling. Store-enabled startup
installs this task patch even before the local catalogue is armed.

## Storefront content provider

Commerce eligibility and UI population are separate services. The native
content path is `store`; its root is `0xf10e895c`. Its ordinary service
loader depends on online user state, so the local implementation serves data at
the read accessors instead of fabricating a network response.

| Wrapper RVA | Helper RVA | Contract while local content is ready |
| --- | --- | --- |
| `0x4c16670` | `0x4c1c440` | State `2`: enumerate content |
| `0x4c166d0` | `0x4c1c410` | Count `PRODUCT_COUNT + 1` |
| `0x4c16950` | `0x4c1bf00` | Convert requested local record into script output |

The original native content model can still have zero stored rows. Accessor
substitution does not insert owned rows or modify managed display-list pointers.
Consequently ID-based actions need the matching local registry too.

### Borrowed record ABI

The adapter builds a `ContentRecord` on the Rust stack and calls original
converter `+0x4c1bf80` synchronously under the native wrapper's UI lock.

| Type | x64 layout |
| --- | --- |
| `ContentString` | `0x10` bytes: data pointer +0, u16 length +8, u16 capacity +0xa, flags +0xc |
| `ContentProperty` | `0x18` bytes: u32 hashed key +0, padding +4, ContentString +8 |
| `ContentVector` | `0x10` bytes: property pointer +0, u16 count +8, u16 capacity +0xa, padding +0xc |
| `ContentRecord` | `0x90` bytes: unused vtable +0, 16-byte ID +8, text vector +0x18, attribute vector +0x28, zeroed native state +0x38 |

Lengths exclude the C-string terminator. Count/capacity are borrowed-view
lengths, not authority to resize or free memory. The converter owns its output
strings, arrays and GC barriers; it must not retain or destroy Rust inputs.
A service-response record on the native asynchronous path is a different,
`0x38`-byte structure. Do not substitute that structure for `ContentRecord`.

### Text and attribute properties

Each record has separate text and attribute vectors.

| Text key | Hash | Value / script-output field |
| --- | --- | --- |
| `title` | `0x72aad81d` | Section/card title; output `+0x10` |
| `body` | `0x8c255aa8` | Section/card description; output `+0x18` |
| `button` | `0x134a257d` | `View` label; output `+0x20` |
| `footer` | `0x67bd5a47` | `Unlocked` or `Local unlock`; output `+0x28` |

| Attribute key | Hash | Value / meaning |
| --- | --- | --- |
| `ct` | `0x6be5e827` | `rowconfig` for header, `item` for cards; converter hashes the value |
| `row` | `0x2f64eb8b` | Decimal `3888475804`, the `misc` group ID |
| `col` | `0x7c2387eb` | Decimal card column; current cards 0 and 1 |
| `prio` | `0x0b771f34` | Native ordering priority; current header 1, cards 2 |
| Name unresolved | `0x3155ed6b` | Direct title-local action URI; only product cards supply it |
| `tid` | `0xf31397a7` | Native action-template alternative; not supplied locally |

Two further recognized keys are `imagepath` (`0x53cc2f40`, normal resource)
and `bigimagepath` (`0xc6276ea7`, large resource). Their consumer meanings are
identified, but their property-vector placement is not exercised by this local
provider. A verified resource naming/loading contract and working native
thumbnails are not implemented. Arbitrary filesystem paths or HTTP URLs are
not established resource bindings.

`row` is a section/group ID, **not a row ordinal** and not the XML category
hash. The native group list includes `0x69e0b8df`, `0x6c43543a`,
`0x504e0c9c` and `0xe7c56e9c`. The local provider uses the last group.
`rowconfig` hashes to `0x65dcaa96`; putting that number's decimal spelling
in `ct` would hash the digits and produce the wrong type.

The native builder selects rowconfig records in one pass and non-rowconfig
cards in another. A header alone produces no product cards. The local header
has no product/action binding: binding a mixed-product section to one logical
product constrains the section and can exclude the other cards.

### Action URI and converted output

For a product with logical ID `example_pack`, the established route shape is:

~~~text
americas://Current/showCommerce?buyCommerce=example_pack&commerceMode=platformCheckout#Code
~~~

The native URI parser handles this locally. Relevant hashes are `showcommerce`
`0x2e0b5246` (dispatch 7), `buycommerce` `0xc9f72e10`,
`commercemode` `0x66b1e35f` and `platformcheckout` `0x52b6b041`.
The exact spelling of the direct-action property `0x3155ed6b` is unresolved;
the hashed-property boundary does not require it.

The output is a native-managed script record of `0x88` bytes. The adapter
checks these fields after conversion:

| Output offset | Header expectation | Product expectation |
| --- | --- | --- |
| `+0x50` | Column 0 | Product index, matching `column` |
| `+0x54` | `0xe7c56e9c` | Same group |
| `+0x58` | Hash of `rowconfig` | Hash of `item` |
| `+0x5c` | Zero | Hash of product logical ID |
| `+0x60` | Zero | Hash of `platformcheckout` |

Observed image-resource strings/hashes occupy output `+0x30..+0x44`.
Other output fields are not a complete public schema.

Only a successful, full (not metadata-only) header conversion sets
`CONTENT_HEADER_VALIDATED`. A bad converter result/field match latches
`CONTENT_FAILED` and disables local content for the process. Changing
`ProductSpec.column` without changing the zero-based output expectation is
therefore not a supported layout customization.

### Native service and parser trace points

These are **observed background paths**, useful when extending the adapter or
porting it to another image. They are not additional hooks installed by the
current implementation.

| RVA / field | Observed role |
| --- | --- |
| `0x3ec2450` | XML loader dispatcher; state 1 routes to the scoped definition loader |
| `0x3ec2620 → 0x3ebd8e0` | Native request path for `store[/variant]/commercedata.xml`; complete endpoint/domain unresolved |
| `0x3ebfb10 / 0x3ebffe0` | Commerce XML open/close callbacks |
| `0x3ec0980 / 0x3ec0ab0` | XML text/attribute callbacks |
| `0x3ec1ad0 / 0x3ec1d40` | XML item dispatch |
| `0x4fc2180 / 0x4fc21c0 / 0x4fc21d0` | Native case-folded identifier hashing; folding table at `0x65b23b0` |
| `0x3ddab20 → 0x3db8a50 → 0x3db97f0` | Platform catalogue method, task creation and first-page start |
| `0x3ddb670 / 0x3ddb720` | First-query continuation starts consumables; second-query success marks catalogue ready |
| `0x3db8e60 / 0x3db8f90` | Enumeration setup/callback copying SDK records |
| `0x3ddb450 / 0x3ddb520` | Join XML `platformProductId` to SDK Store ID; mark matched catalogue product |
| `0x3db90d0 / 0x3db9310` | Price availability fallback / currency formatting |
| `0x8018548` global | Native storefront runtime; model pointer vector +0x90, count +0xa8 |
| `0x32400b0 / 0x323cf00` | Root-model lookup / configuration selecting path `store` |
| `0x323e7d0` | Native content loader; gate via active user and service-state dword +0x280 returned by `0x51181c0` |
| `0x50903f0 / 0x3ecb9b0` | Service-user gate accepts nonzero; normal request machinery for content path `store` |
| `0x323f670` | Completion handler; success state 3, deep-copy response records, publish content state 2 |
| `0x323eea0 / 0x323ef10` | Native content-row deep-copy paths |
| `0x912a028e` | Content-changed listener event identifier, not an RVA |

The native model has a u16 row count at +0x10, pending-record count at +0x1c,
state byte at +0x28, request-in-progress dword at +0x40 and error dword at
+0x44. State 2 alone does not establish a usable catalogue: native failure can
also leave a completed model with no rows. The local read accessors deliberately
avoid changing these owned model fields or emitting a fabricated native service
completion.

The Store builder at script +0x2857d1 obtains fixed groups through wrapper
`0x4c16500`. Its content collector at script +0x2700a7 takes the root ID,
selects section configuration, and the pass at +0x270557 collects product
cards. Commerce-details wrapper `0x4c13c60 → 0x4c1edc0` resolves logical
products for those actions. These relationships explain why XML category IDs,
content root IDs and UI section/group IDs cannot substitute for one another.

## Native interception inventory

The application verifies all listed function entries and the displaced bytes
of every patched call/branch before any mutation. Calls outside the local
scope delegate to original trampolines.

| RVA | Role | Handling |
| --- | --- | --- |
| `0x4c148f0` | Script availability wrapper | Detour; accept only guarded Store contexts |
| `0x3ec2470` | Commerce definition load | Detour; parse embedded XML only for expected owner |
| `0x3ec2300` | XML record reset | Verified native call, not detoured |
| `0x3ec2900` | Parser attach | Verified native call |
| `0x28d6f50` | Parse XML bytes | Verified native call |
| `0x28d6f10` | End-of-input validation | Verified native call |
| `0x10a360` | Shared user-readiness helper | Verified native call; function itself is not patched |
| `0x40eb43a / 0x40eb526` | Store creation/refresh calls to readiness helper | Call-site relays accept required readiness only after Store is armed |
| `0x4c1c440 / 0x4c1c410` | Content state/count | Detours |
| `0x4c1bf00` | Content row | Detour using local borrowed records |
| `0x4c1bf80` | Record converter | Verified native call |
| `0x4c1c120` | ID action predicate | Detour; product true, header false |
| `0x4c1c4e0` | ID readiness/status | Detour; product 0, header 3 |
| `0x4c1c1f0` | Content notification | Detour; consume local notifications without opening UI |
| `0x4c1c240` | User-selected View | Detour; queue local details |
| `0x4c134f0` | Optional service-list wrapper | Detour; scoped completed status 3 |
| `0x44ce460` | Native screen release | Detour; observe exact close, always execute native release |
| `0x3db9877` | First-page SDK-call block | Checked selector-before-call instruction replacement |
| `0x3db98f9` | Query error block | Checked stub restoring inactive selector |

A returning status from these different interfaces is not interchangeable:
content-state `2`, service-list completion `3`, readiness `0/3` and
View `0/8` have different consumers. Small action statuses are not HRESULTs.

The content helper ABIs are summarized below. These are internal native
boundaries, not public DLL exports or a portable frontend API:

~~~rust
extern "system" fn content_state(root: u32) -> u32;
extern "system" fn content_count(root: u32) -> u32;
extern "system" fn content_row(
    root: u32, index: i32, output: *mut c_void, metadata_only: bool,
) -> bool;
extern "system" fn content_actionable(id: *const [u8; 16]) -> bool;
extern "system" fn content_status(id: *const [u8; 16], mode: u8) -> u8;
extern "system" fn content_notification(
    id: *const [u8; 16], flag: u8, parameter: u32,
);
extern "system" fn content_view(id: *const [u8; 16]) -> u8;
~~~

### Availability scope and native error

The native availability chain includes `+0x4c1dff0 → +0x220ed30 →
+0x220dc80` and category-3 checks at `+0x220d9b0 / +0x220da60`.
Connectivity checker `+0x93cdc0` reaches return site `+0x93ce8e`;
helper `+0xf9d80` accepts connectivity levels 3/4 while the offline runtime
reports 1. Failure reason 4 maps through `+0x4ead370` and descriptor
`+0x6187010` to the title's `0x50040000` message. The title formats that
popup at `+0x220cc40`. This is separate from XStore's offline HRESULT
`0x89245301`.

The adapter accepts only script program `0x17ca1d94` with three argument
slots and one result:

| Script PC | Mode | Additional gate |
| --- | --- | --- |
| `0x2c16fb / 0x2c196c` | 1 | Empty 16-byte request; arms local Store |
| `0x29b97a` | 1 | Empty request plus completed local catalogue |
| `0x29b4c9 / 0x29b879 / 0x29ba4d` | 0 | Completed catalogue; permitted request shape |

Post-load request shapes are all-zero, byte 8 equal to 1 with all other bytes
zero, or byte 0 equal to 1 with all other bytes zero. Nonzero shapes additionally
require a validated local header and a supported mode-0 post-load site.

The checked script context layout is arguments pointer +0, results pointer +8,
u32 argument count +0x10 and u32 result count +0x14. The VM pointer is read
from context minus `0x50`; VM+`0x48` points to a frame with PC +0,
program +8 and receiver-frame pointer +0x10. Program ID is +0x10 and
script code-base pointer +0xe8. Availability's request pointer is argument
+8 and mode is argument +0x10. Reads/writes use checked process-memory APIs.
A malformed context takes the original path.

### Readiness fields and service-list completion

`post_load_ready()` requires the armed flag and these manager-relative
conditions, in addition to expected logical IDs:

| Manager offset | Required value |
| --- | --- |
| `+0` | Derived vtable at image `+0x654cdc0` |
| `+0x2b8` | Byte zero |
| `+0x2b9` | Low three bits equal 3 |
| `+0x2e0` | Byte 3 |
| `+0x2f8` | u16 1 |
| `+0x348 / +0x34c` | u32 4 / byte 1: catalogue query completion state |
| `+0x18` | u16 XML count `PRODUCT_COUNT + 1` |
| `+0x308` | u16 SDK product count `PRODUCT_COUNT` |
| `+0x10` | Pointer to XML records; each record's logical ID hash at +8 |

Some byte fields are validated native states without verified public names.
Do not rename all of them “online” or reuse these literal values in unrelated
objects. Local content also requires root `0xf10e895c` and no content failure.

The optional list call is scoped to script `+0x1a0514`, one argument/one
result, a null out-list distinct from a writable result slot, and a receiver
with phase `+8 = 2`, active byte `+0x10 = 1` and root `+0x14 =
0xf10e895c`. Once local content is ready the hook writes result `u64 3`.
The list remains null; product rows come from the local content provider.
Other callers/readiness states use the native wrapper. This supplies the
completion signal the loading script consumes without altering its timeout.

### Catalogue screen lifecycle

Bind the screen only at the verified initial entry, where the receiver owns
the request at `screen+0x1d0`, state `+0x1c = 1` and active byte
`+0x80 = 1`. Post-load updates must identify that same bound screen.

The decorative layer is visible only with state `3`, active `1`,
validated content and a selected u32 index at `screen+0x108` below
`PRODUCT_COUNT`. The notification byte at `+0x1e1` is not visibility.

Release wrapper `+0x44ce460` hides the layer only for the bound screen,
active byte 0, program `0x17ca1d94`, argument/result counts 1/0 and script
PC `0xd9863`, `0x25b4c4` or `0x2c1f38`. Ordinary reference releases
while the screen remains active cannot close the decoration. Native release
always runs. Clearing the binding prevents a late update from reopening it.

### ID-based action routing

Rows and actions share `local_record()`: header and product IDs are recognized
only with local readiness and validated header state. Unknown IDs delegate.

| Operation | Wrapper → helper RVA | Local behavior |
| --- | --- | --- |
| Actionable predicate | `0x4c168f0 → 0x4c1c120` | Header false; valid product true |
| Readiness | `0x4c16550 → 0x4c1c4e0` | Header 3; product 0; no UI side effect |
| Notification | `0x4c16890 → 0x4c1c1f0` | Records a Notification event; no details |
| View | `0x4c16830 → 0x4c1c240` | Queue details; return 0 if opened/already open, 8 for non-actionable records |

Automatic notifications include flag/parameter `false/5000` at script
`+0x1a0bee` and `true/10000` at `+0x205c06`. Neither means a user
clicked. The observed View script site is `+0x34f7e`; View's helper is
identified independently of controller button labels.

The original ID lookup chain `+0x3240090 → +0x323eb60 → +0x323ebd0`
searches native model rows, not the substituted accessors. A virtual card
therefore needs these action hooks even when it already draws correctly.
The native URI helpers include parser `+0x2930890`, readiness
`+0x29314e0` and execution `+0x2931860`. Local View opens host details
instead of executing the platform checkout URI.

## Details, confirmation and input

Native callbacks queue a details request and copy display values into owned
Rust strings. They do not paint, wait for disk I/O, or retain pointers into
title-managed output. Input polling flushes catalogue updates and presents
pending details outside the native UI lock.

| State | Confirm | Back |
| --- | --- | --- |
| View, unowned | Enter Confirm | Close details |
| Confirm | Enter Saving; spawn worker | Return to View |
| Saving | Suppressed while worker runs | Suppressed while worker runs |
| View, owned | Close details | Close details |

Successful save returns to View with ownership true and an unlock-saved note.
Failure returns to View without granting ownership and displays a bounded error.
A new press/release is required for each confirmation step; the opening input
does not also confirm a purchase.

The details interface consumes the shared `CONFIRM`/`BACK` actions:
normally controller A/B and Enter/Escape. Entering details uses the native
card's View/activation route; its displayed button is a native UI concern,
not a new hardcoded X-button requirement in the Rust service.

`details_capturing()` includes a bounded post-close input-release interval.
`settings::input_with_state()` gives it priority and keeps the settings-menu edge state
current. Mouse routing is suppressed through menu-open state as well.
The release-swallow bound is two seconds; stick drift and unrelated inputs
cannot hold the modal open indefinitely.

## Persistent ownership and licence behavior

Startup calls `configure_ownership(title)` after configuring the title's
data/storage directory. The ledger path is:

~~~text
<selected-title-profile-data>/darner-store/<XUID:016X>/purchases.json
~~~

The ledger directory is a sibling of the selected profile's storage directory,
not inside the shader cache or installed package. The default profile uses
`<data>/<TITLE_ID:08X>/darner-store/<XUID:016X>/purchases.json`; other Darner player
profiles use the parent of their selected storage directory.
A launcher may choose a different data root; the Store does not
hardcode one. The process loads saved ownership and `DARNER_DLC_OWNED` once; changes require
a full restart.

Ownership loading and durable-licence queries do not require the Store UI to be
enabled or armed: saved unlocks remain available to licence requery with the UI
off. Associated/entitled catalogue queries use their local responses only once
Store is armed. Closing the screen hides its presentation but does not disarm
the process-wide service.

SDK records and content-row ownership are sampled when requested. Native
callers may cache returned records; the service does not push updated ownership
through native licence-change callbacks. The local details/hero presentation
has its own dirty-state refresh.

Version 1's shape is:

~~~json
{
  "version": 1,
  "title_id": "00000000",
  "user_id": "0000000000000001",
  "purchases": [
    {
      "store_id": "9PN4LLBR8RCH",
      "name": "Ultimate Edition Upgrade",
      "kind": "durable",
      "source": "local_purchase",
      "recorded_at_unix": 1797000000
    }
  ]
}
~~~

The identity values above are illustrative; use the actual title and local
user. This is a local entitlement ledger, not a signed receipt.

| Field | Reader/writer contract |
| --- | --- |
| `version` | Must be integer 1 |
| `title_id` | Exact uppercase eight-digit title hex string |
| `user_id` | Exact uppercase sixteen-digit user hex string |
| `purchases` | Array, at most 4,096 entries |
| `store_id` | Nonempty, at most 64 ASCII characters from letters/digits/`_-.:`; normalized uppercase for lookup |
| `name` | Display metadata supplied by writer; not required by reader for entitlement validity |
| `kind` | Must be `durable` |
| `source` | Reader accepts `local_purchase` or compatibility tag `legacy_LARP_OWNED`; writer creates `local_purchase` |
| `recorded_at_unix` | Nonnegative integer seconds; local record time, not verified account purchase time |

The 12-character registry/XML limit is narrower than the ledger's compatibility
limit. A compatible record source tag does not itself import ownership from a
launcher. Effective durable ownership is the union of the ledger and
`DARNER_DLC_OWNED`. The declaration accepts the existing off/all/ID-list forms;
`0` suppresses only the declaration, not ledger records. IDs compare without
ASCII case sensitivity. Declared ownership is not silently persisted and the
Store shows declared items as Unlocked. Darner's existing `all` behavior for
package-licence queries remains available; a Store purchase alone does not
claim that an unrelated package is installed.

`local_purchase()` accepts only products in the active local catalogue.
The worker's commit sequence is:

1. Validate/normalize the ID and require ownership initialization.
2. Reject data writes inside the source repository.
3. Create the ledger directory and acquire the `purchases.lock` Windows
   file handle with sharing disabled.
4. Re-read and merge committed records from disk under that handle.
5. Validate total count and maximum file size (1 MiB).
6. Write a unique `purchases.<pid>.<counter>.tmp` with `create_new`,
   flush all bytes, close it, and replace `purchases.json` using
   `MoveFileExW(REPLACE_EXISTING | WRITE_THROUGH)`.
7. Update in-memory ownership only after replacement succeeds; report the result
   to the details state machine.

An already owned in-memory ID is an idempotent no-op. Invalid JSON, identity
mismatch, duplicate normalized IDs, size/count errors, lock contention or disk
failure do not grant a new item. A malformed ledger is not silently overwritten.
The Windows handle provides the exclusive lock; an empty lock file left on disk
does not itself mean the ledger is locked. Non-Windows replacement uses rename;
the Windows share-mode lock is not a cross-platform locking implementation.

Catalogue/details ownership, owned-only enumeration and durable-licence queries
use the same effective ownership lookup, combining saved records with
`DARNER_DLC_OWNED`. Already returned valid/invalid licence handles are
sentinels; a cached invalid handle is not dynamically changed after Unlock.
Licence-change registrations do not deliver refresh callbacks. A title may need
to requery or restart to observe newly unlocked state.

Deleting the ledger removes that entitlement source on restart, but does not
edit native saves, reset appearance/inventory already serialized by the title,
or revoke external account ownership. No package mount/download happens here.

## Presentation API and customization

`Catalogue` supplies owned title/description strings, an `Edition` and
ownership. `Details` adds `Phase::{View, Confirm, Saving}` and an optional
note. The painter selects badge/action wording such as Unlocked, Unlock,
Confirm unlock and Saving.

Catalogue decoration and modal details use independent overlay slots.
Composition order is Catalogue, Middle/settings, Corner, Top, Modal.
Catalogue decoration does not supply native card hitboxes or capture their input.
The painter returns RGBA display-value pixels, rasterized when the view changes
or output resizes and then cached for composition.

The procedural palette is violet `#3B146B`, purple `#7B208F`,
magenta `#C9349B`, pink `#F36A78`, coral `#F87572`,
orange `#FF9B55` and warm yellow `#FFB458`. The artwork is local geometry.
The catalogue's bottom 15% is transparent, preserving native footer controls.
It requires alpha blending and rejects invalid/over-4K-pixel-area outputs;
unsupported composition omits optional decoration.

The catalogue has two fixed presentation editions and feature lists. A generic
storefront should introduce explicit presentation metadata rather than infer
every non-Vintage product is Ultimate. Painting, policy and catalogue identity
are separate extension points.

## Developing another catalogue or storefront

### Add or replace a local durable item

1. Allocate a stable platform ID, unique logical ID and unique 16-byte content
   ID. Keep them distinct from the header, and do not reuse a removed item's ID
   for a different product.
2. Define the platform ID once as a Rust C-string constant, add its XML token
   to `render_xml()`, and add a `ProductSpec`.
3. Add the XML Product with the same logical ID, rendered platform ID and
   category membership. Keep the expected category aligned with
   `catalogue_ids()`; changing category count requires changing validation.
4. Update `PRODUCT_COUNT`, registry and tests. Derived record counts use it;
   XML content and token handling still need explicit edits.
5. Set `column` to the zero-based product index, retain `misc` grouping,
   and construct the local action URI with the same logical ID.
6. Extend presentation metadata/feature lists if the item needs a distinct style.
7. Verify parsing, SDK enumeration, full header/card conversion, action routing,
   confirmation, disk failure, restart ownership and licence requery.

This is a compile-time catalogue. Editing or adding an XML file beside darner.exe
does not change it. A runtime catalogue file, schema/version validation,
localization, sorting, alternate groups and pagination would be additional work.

### Replace the frontend

A different frontend can reuse `products()`, committed ownership checks and
the local purchase service while supplying its own selection/details UI.
Several helpers are `pub(super)` or private because their caller is the
current adapter; a reusable frontend boundary would need deliberate visibility
and typed API design. Do not bypass product allowlisting or commit-before-owned
semantics by writing directly into the ownership map.

Keeping the native card grid requires the section/card converter and ID action
registry described here. Replacing it completely with a host UI can avoid those
presentation-specific records, but still needs activation, input/lifecycle and
ownership integration. The two approaches are not interchangeable by changing
XML alone.

### Additional item types and content delivery

The implemented transaction grants a local **durable identifier**. Consumable
balances/fulfillment, subscriptions, downloads, install progress, arbitrary
mod activation and feature execution are not implementations hidden behind
the URI string. Each needs a separate validated service/policy and, where
appropriate, content installation/mounting.

## Activation, packaging and diagnosis

`DARNER_OFFLINE_STORE` is sampled once through Darner's shared switch parser.
`1`, `on`, `true` and `yes` enable it; unset or an off word (`0`, `off`, `false`,
`no`) disables it. Case and surrounding whitespace are ignored.
`installed()` is published only after all bindings are installed; a verified
Store entry calls `arm()`. The armed state is process-wide and not equivalent
to screen visibility.

The runtime packager configures `-OfflineStore` and activates it after the
launcher's `DARNER_*` environment cleanup. It creates `store-series-s.cmd`
and `store-series-x.cmd`. It does not select a save/data directory, create
ownership, or edit shader caches. A launcher clearing the environment after
activation will disable the opt-in.

Use symptoms to identify the contract to inspect:

| Symptom | Check |
| --- | --- |
| Immediate `0x50040000` | Correct image/installation; script site/mode/request guard; native availability path |
| Grey loading tiles then error | User-readiness relays, XML completion, async result ordering and both product queries |
| Blank page with no cards | All three catalogue representations; root/state/count; rowconfig plus item rows; group/type/action hashes |
| Visible but inert card | ID registry, full header validation, actionable/status/View hooks |
| Details opens without selection | Notification incorrectly treated as View |
| Catalogue waits despite ready products | Scoped optional service-list completion; do not globally alter timeouts |
| Mixed-product section rejects items | Header accidentally has a product/action binding; column mismatch |
| Unlock appears lost after restart | Actual data root/title/XUID, valid JSON, successful replacement and complete process exit |
| Licence still appears cached | Requery behavior and absence of dynamic licence-change callbacks |
| Appearance survives ledger deletion | Title save state is independent of local entitlement records |

Normal logs report readiness, loaded ownership, saved local purchases and
actionable failures. Detailed hostname/caller sampling and external observers
are diagnostic tools, not Store service dependencies.

## Validation boundaries and unresolved work

Regression coverage checks native record layouts and callback order, XML token
linkage, typed guard rejection, parser completion/partial cleanup, inline and
queued completion, content-field validation, notification/View separation,
screen visibility, input release, confirmation, failed writes and restart
ledger loading. Painter and packaging checks cover output bounds, slot isolation
and launcher activation.

For a developer validation run on Windows, choose filters appropriate to the
change, for example:

~~~powershell
cargo test -p darner offline_store -- --test-threads=1
cargo test -p darner-hle --lib offline_store -- --test-threads=1
cargo test -p darner-hle --lib xstore -- --test-threads=1
cargo test -p darner-gpu --lib overlay::store -- --test-threads=1
python -m unittest discover -s tools/offline-store -p "test_*.py"
~~~

Unit tests model native contracts; they do not execute the full title's parser,
script or converter. Native gameplay checks must separately exercise entering
Store, selecting both cards, details/reopen, confirmation/cancel, failed-write
handling and ownership after a complete restart.

The known limits are: one supported executable identity, a recovered XML subset,
one content group and page, two durable products, a fixed presentation
edition model, no verified native image-resource binding, no real backend or
account receipts, and no install/consumable/subscription service. A portable API
or complete remote catalogue schema is not established by these bindings.
