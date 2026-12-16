# F1 benchmark: automatic settings tuning

**F1 → Quick tools (T) → Settings advisor → Run benchmark** tunes the graphics settings for one
goal on your PC. It measures, picks the settings and saves them as a named settings profile.
Your own saves and settings are never changed.

## 1. The plan page

Choosing **Run benchmark** on a goal opens the plan page first. Nothing starts until you select
**Start benchmark**.

| Row | What it shows |
|---|---|
| Goal | The advisor goal you chose (Stable 30, Best FPS, Balanced, Max quality, Native, Low latency). |
| Console profile | **Xbox Series X** or **Xbox Series S**. Left / Right (or Enter) switches it. The run measures with that console profile and saves it in the result. Series S is the profile for 8 GB cards. If `--console` is on the command line, that choice is fixed. |
| 1. Baseline | One flight with every setting at its best value. It includes the restart into the Benchmark profile. |
| 2., 3., … | One row per setting the run tests, with the number of flights (or restarts) and their time. The list on the right shows each setting's values, from the best picture down. |
| Final check | The picked settings flown together over the whole fast part of the route. |
| Estimated time | The whole run, in minutes. |
| Replaces | Only when all six settings slots are in use: Left / Right picks the slot the result replaces. |
| Saved as | The result's name, such as `Balanced - Series S`. A Series S result never replaces a Series X one. |
| Start benchmark | Starts the run. |

## 2. What it tests

Settings that apply while the game runs come first. Each value costs one 25 s flight.

| Step | Values (best first) |
|---|---|
| Upscaler mode | quality → balanced → performance → ultra performance (Max quality: native → quality → balanced → performance; Native leaves this step out and runs with the upscaler off) |
| Texture detail | full → 1 level down → 2 levels down |
| Draw distance | 100% → 80% → 60% |
| Crowd and traffic | 100% → 65% → 40% (both densities together) |

Settings that only apply at a start come last. Each value costs a restart into the Benchmark
profile.

| Step | Values (best first) |
|---|---|
| Ray tracing | hardware → software → off |
| Distant RT shadows | on → off |

A step is left out when an environment variable or a command-line option fixes its setting,
or when this build does not have it. Ray tracing (and its shadows) is left out on cards that run
without it by default (AMD RX 6000, 8 GB cards), unless you chose a ray tracing value yourself.

Every flight runs with the frame rate uncapped and frame generation off, so the numbers show
what the card renders. Low latency also turns Reflex on. Native turns the upscaler off at the
full render size.

## 3. How it picks

1. **Baseline:** every step at its best value.
2. **Steps:** each lower value is flown once, with every other step at its best. A step that
   needs no restart stops going down once a value gains under 2%. Its lower values are skipped
   and the estimate shrinks.
3. **Pick:** from those numbers (each step's factor against the baseline):
   - **Stable 30, Balanced, Max quality, Native:** start from the best picture. Then take the
     step down that gives the most FPS for the least picture until the goal is reached on
     paper. Picture cost per level: ray tracing 1.5, upscaler mode 1.0, texture detail 0.8,
     draw distance 0.7, crowd and traffic 0.6, distant RT shadows 0.5.
   - **Best FPS:** keep each lower value that gives 3% or more over the value kept so far.
   - **Low latency:** the same, for the 99th-percentile frame time.
4. **Final check:** the picks fly together over the whole fast part of the route. If they miss
   the goal, one more step down is checked, twice at most. If the baseline already meets the
   goal, the run skips the steps and only checks it.

Goals: Stable 30 needs 29.7 FPS with p99 ≤ 36 ms and no frame over 50 ms. Balanced needs
45 FPS with p99 ≤ 33.4 ms. Max quality and Native need 30 FPS with p99 ≤ 50 ms. If Stable 30
never holds, nothing is saved. Any other goal saves its best check.

## 4. How long it takes

The plan page and the toasts during the run show **about N min**. The estimate starts from
these times:

- a measured step without a restart: about 45 s (shaders settle, 25 s flight);
- a step with a restart: about 3 min (boot, stand-up, warm-up flight, the step's flight);
- the final check: about 2 min more (the whole fast part, and its warm-up).

During the run the estimate replaces those times with the ones this PC takes. Skipped values
also take time off.

| Typical run | Time |
|---|---|
| Balanced, ray tracing tested (9 live values, 3 restarts, check after a restart) | about 24 min |
| Balanced on a card without ray tracing (no restarts after the first) | about 12–13 min |
| Max quality where the baseline already meets the goal | about 6 min |

## 5. During the run

The game restarts as the hidden Benchmark profile, with Darner's own save. Each flight shows a
toast: `Benchmark 5/14 • Texture detail: 1 level down • about 15 min left`. **F1** or **Esc**
(or the pad's menu chord, or Back) cancels at any time. Your settings go back and the game
returns to your profile. If the run is cut off by a crash or by closing the game, the next start
puts your settings back as well.

## 6. Results

At the end the game restarts into your profile and opens **F1** on the **Benchmark results**
page:

- the goal and console profile, and the slot the result was saved to;
- the final check's numbers (FPS, p99, worst frame time);
- the baseline's FPS;
- each setting's pick, with the FPS it gained over the baseline (or **best** when it stayed at
  the best value).

**Load this profile** applies the saved slot. The same page is in the advisor as **Last
benchmark results**. It is kept in `GraphicsProfiles\last-benchmark.txt` beside `settings.ini`.
The saved slot is a normal settings profile (**Quick tools → Profiles**). It holds your settings
with the run's picks, the console profile and the goal's own settings on top (the 30 FPS cap for
Stable 30, Reflex for Low latency). Settings the run only fixed for measuring, such as the
uncapped frame rate, get your own values back.

## 7. Files

While a run is on, `optimise\` beside `settings.ini` holds the job (`job.ini`: steps, flights so
far, the run's own timings) and byte-for-byte backups of `settings.ini` and `menu_style.ini`. All
of it goes when the run ends.
