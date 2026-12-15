# The fixed benchmark save

`bench-base\saves\` is the one save every benchmark starts from, so every run starts from the same place. It is
the owner's own save, shipped by the owner's decision (2026-12-06). The files are the title's own save format and
were not edited. The character loads seated at the beach bar (not in a vehicle), and the UI setting "Bottom Right
Prompts" is already Off. `bench-base\seated` marks that: a run with this save pushes the left stick forward once to
stand up before it flies.

Darner builds these files into the executable (`crates/darner-hle/src/optimise.rs`). F1 > Tools > Settings advisor
writes them, at every start of a benchmark run, into the hidden Benchmark profile's own folder
(`<data>\7952987A\profiles\benchmark\saves`) and nowhere else: a player's saves are never touched.

`..\routes\cam-city.txt` is the route the benchmark flies (the free camera over downtown streets), built into the
executable as well (`crates/darner-gpu/src/route.rs`, `CITY`).
