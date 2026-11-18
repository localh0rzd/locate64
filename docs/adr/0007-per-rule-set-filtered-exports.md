# Path restrictions are enforced by filtering Exports per Rule set

Users can be restricted to subtrees (allow/deny Access rules, deny wins), and clients can download Indexes for Local search. So a restricted User must never receive Entries outside their Rule set, including ancestor directories. The Server builds a filtered Export per distinct effective Rule set and caches it, so Users with identical rules share one Export and its Chunks. We rejected turning off Local search for restricted Users, because that would make restrictions and offline search mutually exclusive.
