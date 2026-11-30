# Query dates count days in the searcher's time zone

Calendar dates in `modified:` and `created:` (`2024`, `2024-03`, `2024-03-15`, and the same forms in comparisons and ranges) mean that year, month or day in the **Query time zone**, not in UTC. The Query time zone is the searcher's own zone, as a full set of IANA rules (for example `Asia/Tokyo`), not a fixed offset. That way a range that crosses a daylight-saving change is still whole local days at both ends. Relative ages (`7d`, `<2w`) are unaffected: they are measured from "now", which has no zone.

For Local search, the zone is the system's. A Server search evaluates the Query on the Server, so the client sends its zone with each search request. The Server never uses its own zone: a client in Tokyo searching a Server in Frankfurt means Tokyo days. A request that names no zone is evaluated in UTC, which keeps older clients and hand-written requests working as before. An unknown zone name is a request error, not a silent fallback.

This replaces the earlier rule in `docs/design.md` §4 that all Query times are UTC. That rule was made when no client showed dates. Since settings-window/22 the GUI shows every date in the local zone, so a UTC day and the date a user reads in the list disagreed near midnight (search-window/19).

## Considered Options

- **Keep UTC and say so in the UI** (a tooltip on the Modified column, a line in the query help): rejected. It is cheap, but the mismatch stays for everyone outside UTC, and a date typed from the list still misses files near midnight.
- **The Server's zone for Server search**: rejected. The person typing the date sees it in their own zone, and one Server serves clients in several zones.
- **Send a fixed UTC offset instead of a zone name**: rejected. The offset right now is wrong for dates on the other side of a daylight-saving change, by an hour at one end of a range.

## Consequences

Core needs a time zone database that also works on wasm32 and Windows (one is bundled where the OS has none). The parsed Query keeps calendar dates as dates. They become instants only when a search runs with a `SearchContext` that carries the zone, so the same Query can be evaluated for clients in different zones. The web host sends the zone the browser reports.
