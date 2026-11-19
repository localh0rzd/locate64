# 01: Full Query grammar with positioned parse errors

**What to build:** Grow the minimal Query from issue 00 into the full grammar (see `../spec.md`, "Query language"). Bare terms match as case-insensitive substrings of the name. A term with `*` or `?` is a whole-name glob. A term containing a path separator matches the full Published path. Terms are ANDed; `-term` negates; `OR` and parentheses group; `"quoted terms"` match literally. Keywords and modifier names are case-insensitive. The parser exposes a public AST with byte positions for every term and modifier (the search window's chip sync and narrowing depend on it). Malformed Queries return an error naming the problem and its position. Tested through the core API with fixture trees.

**Blocked by:** 00

**Status:** done

- [x] Bare term matches as a substring of the name; `*.mkv` matches whole names only (not `foo.mkv.part`)
- [x] A term with a path separator matches the full Published path
- [x] AND, `-term`, `OR` and nested parentheses evaluate correctly
- [x] Quoted terms match spaces and syntax characters literally
- [x] `OR`/`or` and `Type:`/`type:` are accepted alike
- [x] The public AST gives the byte range of every term and modifier
- [x] Unbalanced parentheses, a dangling `OR`, an unknown modifier and an unterminated quote each give an error with position
- [x] Tests go only through the core public API (Query in, Hits or error out)
