---
name: board-layout
kind: workflow
description: >
  How to arrange a board's elements: sketch the rows first, size each element
  by what it shows, let a lead read as the lead, line up column edges and leave
  no leftover space. Read before laying out any board. Do NOT use for the YAML
  grammar or the check loop (use chart).
metadata:
  author: fivetran
---

# Board Layout

`chart` says what YAML is valid; this page says how to arrange a board's elements.

**Sketch the layout before any YAML.** List the questions the board answers, give each an element
(a chart, a KPI, a table or text), and write one line per row, such as `3: chart 1/2 | chart 1/2`.
Add KPIs when a question asks for a headline number, not by habit.

**Size each element by how much it shows; order it by priority or sequence.** These are separate
decisions. A dense answer earns width but may not be critical, so a full-width chart may sit at
the bottom. Otherwise follow the subject's natural sequence, such as a process from prospect to
won.

**A lead reads as the lead.** When one question dominates or unites the board, its chart leads: near
the top, at full width or two thirds beside one supporting chart. Nothing near it may rival its
size: under or beside a two-thirds lead, charts go in thirds or narrower. When no question
dominates, rows split evenly.

**Column edges line up or differ plainly.** Each row's dividing lines, a KPI row's included,
either meet the lines of the row above or sit clearly apart from them. Two thirds over halves, or
over quarters, nearly meets and reads as a mistake.

**Avoid leftover space.** Charts in one row stretch to a shared height; tables, KPIs and text
don't, so beside a taller chart they leave a hole beneath. Stack them until they match its height,
or give them a row of their own. A table takes only the width its columns need.

**A dense board fits its answers on one laptop screen.** For a board read at a glance, such as an
operating or finance review: set the board's `width: 1440`, a laptop's full screen, and make the
first row three columns of stacked elements: a KPI rail, the lead, and a stack of two supporting charts. Detail, such as a
table, takes the row below.

```yaml
width: 1440
variables:
  date_range:
    input: daterange
rows:
- cols:
  - width: "17%"
    rows:
    - kpi_bookings
    - kpi_active_subs
    - kpi_win_rate
  - width: "55%"
    rows:
    - bookings_trend
  - width: "28%"
    rows:
    - win_rate_trend
    - plan_mix
- cols:
  - accounts_table
```

The rail is as wide as its longest KPI label needs, the lead takes the most, and the stack keeps
two charts readable. Stack the rail until it matches the lead's height.

**An intro is plain text at the top, or there is none:** what the board covers and the period it
shows. Never a tinted block.

**Check the render as a whole.** Does the lead read as the lead? Do the column edges line up? Is
any space left over?
