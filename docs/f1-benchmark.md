# F1 benchmark: automatic settings tuning

**F1 → Quick tools (T) → Settings advisor → Run benchmark** tunes the graphics settings for one
goal on your PC. It measures, picks the settings and saves them as a named settings profile.
Your own saves and settings are never changed.

> **In the native version nothing flies.** The character stands at three places in the city, one after the other, and every
> setting value is measured at each. Where this page says "flight" or "the route", read: a measurement at those
> places. A picture that stands still for minutes is how it should be; section 5 says more.

## 1. The plan page

Choosing **Run benchmark** on a goal opens the plan page first. Nothing starts until you select
**Start benchmark**.

| Row | What it shows |
|---|---|
| Goal | The advisor goal you chose (Stable 30, Best FPS, Balanced, Max quality, Native, Low latency, Stable 60). |
| Console profile | **Xbox Series X** or **Xbox Series S**. Left / Right (or Enter) switches it. The run measures with that console profile and saves it in the result. Series S is the profile for 8 GB cards. If `--console` is on the command line, that choice is fixed. |
| Resolution | **As set now** or one of the resolution setting's sizes. Left / Right goes through them. |
| Ray tracing | On (hardware) or off. Left / Right switches it. |
| Ray Reconstruction (DLSS) | On or off. Shown only while ray tracing is on. NVIDIA cards only. |
| DLSS 5 | Neural rendering on or off. NVIDIA cards only. |
| 1. Baseline | One flight with every setting at its best value. It includes the restart into the Benchmark profile. |
| 2., 3., … | One row per setting the run tests, with the number of flights (or restarts) and their time. The list on the right shows each setting's values, from the best picture down. |
| Final check | The picked settings flown together over the whole fast part of the route. |
| Estimated time | The whole run, in minutes. |
| Replaces | Only when all six settings slots are in use: Left / Right picks the slot the result replaces. |
| Saved as | The result's name, such as `Balanced - Series X - 2560x1440 - RT on`. A result for another console profile, resolution or ray tracing choice never replaces this one. |
| Start benchmark | Starts the run. |

The four choices start at what you run now. The benchmark never tunes them: every flight runs
with them and the saved profile keeps them. A row is left out when an environment variable or a
command-line option fixes that setting. Ray Reconstruction and DLSS 5 need DLSS as the upscaler,
so with either one on, the run measures and saves with DLSS (on Native, DLSS at the full render
size: DLAA). The resolution takes effect at a start; the first restart applies it.

## 2. What it tests

Settings that apply while the game runs come first. Each value costs one 25 s flight.

| Step | Values (best first) |
|---|---|
| Upscaler mode | quality → balanced → performance → ultra performance (Max quality: native → quality → balanced → performance; Native leaves this step out and runs with the upscaler off) |
| Texture quality | full → 1 level down → 2 levels down |
| Draw distance | 100% → 80% → 60% |
| Crowd and traffic | 100% → 65% → 40% (both densities together) |

With ray tracing on, one setting that only applies at a start comes last. Each value costs a
restart into the Benchmark profile.

| Step | Values (best first) |
|---|---|
| Distant RT shadows | on → off |

A step is left out when an environment variable or a command-line option fixes its setting,
or when this build does not have it.

Every flight runs with the frame rate uncapped and frame generation off, so the numbers show
what the card renders. Low latency also turns Reflex on. Native turns the upscaler off at the
full render size.

## 3. How it picks

1. **Baseline:** every step at its best value.
2. **Steps:** each lower value is flown once, with every other step at its best. A step that
   needs no restart stops going down once a value gains under 2%. Its lower values are skipped
   and the estimate shrinks.
3. **Pick:** from those numbers (each step's factor against the baseline):
   - **Stable 30, Stable 60, Balanced, Max quality, Native:** start from the best picture. Then take the
     step down that gives the most FPS for the least picture until the goal is reached on
     paper. Picture cost per level: upscaler mode 1.0, texture quality 0.8,
     draw distance 0.7, crowd and traffic 0.6, distant RT shadows 0.5.
   - **Best FPS:** keep each lower value that gives 3% or more over the value kept so far.
   - **Low latency:** the same, for the 99th-percentile frame time.
4. **Final check:** the picks fly together over the whole fast part of the route. If they miss
   the goal, one more step down is checked, twice at most. If the baseline already meets the
   goal, the run skips the steps and only checks it.

Goals: Stable 30 needs 30 FPS with p99 ≤ 36 ms and no frame over 50 ms. Stable 60 needs
60 FPS with p99 ≤ 20 ms and no frame over 33.4 ms (never under 30). Balanced needs
45 FPS with p99 ≤ 33.4 ms. Max quality and Native need 30 FPS with p99 ≤ 50 ms. Every limit has
2% slack, so 29.8 FPS counts as 30 (Stable 30 at least 29.4 FPS, p99 36.7 ms, worst 51 ms). If
Stable 30 or Stable 60 never holds, nothing is saved and the note shows the best check's FPS, p99 and worst
frame, so you can see which limit missed. Any other goal saves its best check.

Every flight runs uncapped, even when your own frame-rate cap is 30. Only an environment variable
(`DARNER_FRAME_RATE`) can keep the cap. The plan page then warns that the FPS numbers stop at
the cap.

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
| Balanced with ray tracing on (9 live values, distant RT shadows, the check after a restart) | about 18 min |
| Balanced with ray tracing off (no restarts after the first) | about 12–13 min |
| Max quality where the baseline already meets the goal | about 6 min |

## 5. During the run

The game restarts as the hidden Benchmark profile, with Darner's own save. Each flight shows a
toast: `Benchmark 5/14 • Texture quality: 1 level down • about 15 min left`. **F1** or **Esc**
(or the pad's menu chord, or Back) cancels at any time. Your settings go back and the game
returns to your profile. If the run is cut off by a crash or by closing the game, the next start
puts your settings back as well.

The native version flies nowhere. It puts the character at three places in the city, one after the
other, and measures every setting value at each of them while the character stands there. A message
before each says how far the run is, what it tries and about how long it still takes. A run takes
about 10 to 15 minutes.

In the native version the benchmark plays in a copy of your saves. If the world is not there within five
minutes, or a step of the run hangs for as long, the run ends by itself, the game returns to your
profile and a note says why.

If the route cannot start, that flight counts as failed and the run goes on. This happens when
the character never holds the route's first point, mostly because the game runs at a few FPS at
those settings, for example native 4K over the card's memory. The baseline gets one more try. If
it still cannot fly, nothing is saved and the note asks for a lower resolution or ray tracing off
on the plan page. A lower step value that cannot fly is simply never picked.

## 6. Results

At the end the last toast says the game now restarts into your profile and that this is normal.
The plan page's help says it too. Five seconds later the game restarts, once, and opens **F1**
on the **Benchmark results** page:

- the goal and console profile, and the slot the result was saved to;
- the final check's numbers (FPS, p99, worst frame time);
- the baseline's FPS;
- each setting's pick, with the FPS it gained over the baseline (or **best** when it stayed at
  the best value).

**Load this profile** applies the saved slot. The same page is in the advisor as **Last
benchmark results**. It is kept in `GraphicsProfiles\last-benchmark.txt` beside `settings.ini`.
The saved slot is a normal settings profile (**Quick tools → Profiles**). It holds your settings
with the run's picks, the plan's choices (console profile, resolution, ray tracing, Ray
Reconstruction, DLSS 5) and the goal's own settings on top (the 30 FPS cap for Stable 30, Reflex
for Low latency). Settings the run only fixed for measuring, such as the
uncapped frame rate, get your own values back.

## 7. Files

While a run is on, `optimise\` beside `settings.ini` holds the job (`job.ini`: steps, flights so
far, the run's own timings) and byte-for-byte backups of `settings.ini`, `menu_style.ini` and
`dlss5.ini`. All of it goes when the run ends, and your files are put back as they were.
