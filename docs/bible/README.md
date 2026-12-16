# TDIGI design bible

Read this before changing the TDIGI UI or how it responds to input. It records how the app should look and feel, which references to compare against, and the project rules that apply to UI work.

**Draft for Edmund to mark up.** Lines marked **Pending** wait on the redesign prototypes. Lines marked **To confirm** are claims nobody has checked yet.

## Contents

| File | What it covers |
| --- | --- |
| [interaction.md](interaction.md) | Waterfall and spectrum feel: zoom, pinch, wheel, pan, click-to-tune, drag. Compared with SDR++ and KiwiSDR. Known bug history. |
| [visual.md](visual.md) | Taste rules: colours, spacing, type, things to avoid. Waterfall colour map guidance. |
| [rules.md](rules.md) | Frontend parity, UI strings, verification, prototyping. |
| [references/references.md](references/references.md) | Reference screenshots, where each came from, and source links. |

## Checklist before handing off UI work

1. Compare the change against [interaction.md](interaction.md) and [visual.md](visual.md).
2. Check frontend parity and string rules in [rules.md](rules.md).
3. Run the checks listed in [rules.md](rules.md#verify-your-own-changes) and look at screenshots of the changed screen.
4. List anything in this bible the change does not meet, and why.

## Keeping this file current

Edmund owns the wording and the taste calls here. When he corrects a look or a behaviour, update the matching section in the same PR as the fix.
