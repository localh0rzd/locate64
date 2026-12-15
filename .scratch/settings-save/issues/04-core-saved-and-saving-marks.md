# 04: Core: "✓ Saved" and "Saving…" per field

**What to build:** The view says, per field, check box, choice and Web link row, whether it was **just saved** or is **saving** (sent, waiting for the Server). "Just saved" carries a sequence number or similar so the host can fade the mark after about 2 s and start it again for the next save. The fading is the host's business. Errors stay as they are. See spec "Saving".

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Core tests:
  - a config write marks the field saved once it succeeds;
  - a Server write is saving until answered, then saved or not saved;
  - a second save of the same field gives a new mark;
  - a failed write gives no Saved mark.
