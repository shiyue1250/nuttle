# Connect a site Nuttle doesn't support yet

You do the work; the person only browses. Nothing here changes Nuttle's code or needs a restart.

Use this when the person wants data from a site that is not in `list_platforms`, or when a connected platform shows data that `list_sources` doesn't have yet.

## 1. Make sure the site is being recorded

- A connected platform (`list_platforms`): nothing to do.
- Any other site: `request_access(action="discover", value="*.<domain>", reason="<why, in the person's language>")`. Use the `*.` form (e.g. `*.example.com`): pages often load their data from another subdomain (an API or mobile host), and a bare host only records that one host. It becomes a request the person approves in the Nuttle console; check it with `get_approval`. If they say no, stop.

## 2. Let the person browse

Ask them to open the pages that show the data (a search, a list, a detail page) in their own browser, as they normally would. `wait_for_capture(path_contains="<domain>")` returns once something arrives. You never browse on their behalf.

## 3. Find the data

- `list_endpoints` lists every captured endpoint (host + path) with how many times it was seen.
- `sample_raw(path_contains="<path fragment>", pick="largest")` reads the real JSON. Read long bodies in chunks with `offset`.
- What can be captured: JSON responses, and JSON embedded in a page (`<script type="application/json">`, `application/ld+json`, `window.__INITIAL_STATE__`-style globals). A page whose data is only in plain HTML cannot be mapped — tell the person instead of guessing.

## 4. Register a mapping

`add_mapping(pattern, item_path, fields, kind="record")`

- `pattern`: a fragment of the endpoint path that only this endpoint has.
- `item_path`: dot path from the response root to the array of items (`data.list`); `""` if the response itself is the array.
- `fields`: target field → source path inside one item. Dots read nested values; append `/100` or `/10000` to convert units. **`id` is required** (it de-duplicates records); use the item's own stable id, or its URL when there is none.
- `kind`: `record` for anything (queried with `query_entities`); `product` only for goods, with the fixed fields id title short_title shop price commission commission_rate month_sales cumulative_sales stock shop_rating cover (`extra.` prefix for anything else).
- Registering the same `pattern` again replaces the rule. History is re-parsed right away, so the person doesn't need to browse again.

Only map fields you saw in the sample. Do not invent paths.

## 5. Verify

- `list_sources` shows the new source and how many records it has.
- `query_entities(source="<source from list_sources>", limit=2)` — compare both records with what the page shows, especially amounts (often in cents) and percentages (often ×10000). Fix the rule with another `add_mapping` if anything is off.
- `remove_mapping` deletes a rule you no longer want.

## Beyond mappings

Mappings only turn JSON into records. Downloadable media (videos, images) needs a plugin; plugins come with platforms or from the plugin store, and only the person installs them in the Nuttle console. You cannot register plugins.
