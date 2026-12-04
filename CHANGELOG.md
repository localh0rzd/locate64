# Changelog

## Unreleased

- The Server's default `bind` moved from `127.0.0.1:8080` to `127.0.0.1:26464` (ADR-0014). A `bind` in the seed file or `LOCATE64_BIND` keeps its port; an install that relied on the default is now on port 26464. The Docker image, the examples and the docs use 26464 too.
