# smithay-clipboard patch

Source: github.com/pop-os/smithay-clipboard, tag `sctk-0.20` (859b02c8), its `src/` and `Cargo.toml`.

Change, `src/mime.rs`: an allowed type ending in `;*` matches an offered type of that name whatever its parameters, and
the data comes back under the offered name. Upstream matches the whole string, so an app cannot ask for a type whose
parameters it does not know, such as the `;windows_formatname="..."` of a clipboard type. A `.desktop` file that names
the types an app accepts cannot hold parameters, since `;` separates its list.

Change, `src/dnd/state.rs`: a drop target's types are matched the same way, so `;*` takes a dragged type with whatever
parameters it has. A browser hands a dragged picture over as `application/octet-stream;name="..."`.

Change, `src/lib.rs`, `src/worker.rs`, `src/state.rs`, `src/wait.rs`: a load does not wait forever for the program that
owns the selection. On the window's thread it waits at most `TIME_LIMIT` in all. `load_elsewhere` loads from another
thread and gives up only after `IDLE_LIMIT` without a new byte. Upstream waits on the caller's thread with no limit, so
an owner that never answers stops the app. Each load has its own reply channel.

Drop this folder and the `[patch]` entry in the root `Cargo.toml` when the pinned clipboard library can list or match
types this way.
