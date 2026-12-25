# 11: Which removals should ask first, and closing with the browser's Back

**What to decide** (found in the review of 06; all older than settings-save):

1. The spec says a row's Remove is neutral "because it asks first". In the web app some act at once: revoking an API token, ending a session, removing an Access rule, a Remap rule or an exclusion. The desktop asks before revoking a token. Should all of them ask, or only the ones that cannot be put back by hand (token, session)?
2. Decided 2026-12-25: the browser's Back asks too. Built in 14.
3. When Save (from the footer or the close question) is refused in another category, the window stays open but the category on screen shows nothing about why. Should the window go to the category with the error?

**Status:** needs-triage
