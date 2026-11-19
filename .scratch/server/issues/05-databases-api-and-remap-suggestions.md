# 05: Databases list, Database/Root admin API and suggested Remap rules

**What to build:** A User-facing Databases list returning, for each Database the User can see, its name, Index version, last Update time, Entry count of the User's view, Transform and Update state; Databases they can't see are omitted. Admin CRUD for Databases, Roots (Scan path, Published path, exclusions, options, Transform) and schedules, validated with the core Config rules. Admin-set suggested Remap rules per Database that Users can read (ADR-0006).

**Blocked by:** 04

**Status:** ready-for-agent

- [ ] The list includes only visible Databases with the listed fields; Entry count reflects the User's view
- [ ] A hidden Database's name never appears in any response for that User
- [ ] Admin can create, edit and delete Databases and Roots; invalid ones are rejected with field-level errors
- [ ] Scan paths never appear in non-Admin responses
- [ ] Suggested Remap rules can be set by the Admin and read by Users who can see the Database

## Comments

- From server/02: `GET /api/v1/admin/databases` (Admin-only) already exists as the seeding test seam; under story 78 its shape is a v1 contract, so adopt or extend it rather than replacing it. Databases missing from the seed are not deleted, so renaming one in the seed leaves the old one registered until this ticket's delete exists.
