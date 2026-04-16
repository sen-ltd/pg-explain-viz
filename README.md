# pg-explain-viz

Render PostgreSQL `EXPLAIN (FORMAT JSON)` output as a tree, locally.

```
Sort on users.created_at DESC (cost=152.34..154.84 rows=1000 width=36) [actual=18.512ms rows=1000 loops=1]
└── Hash Join on (p.user_id = u.id) (cost=4.50..95.20 rows=1000 width=36) [actual=14.901ms rows=1000 loops=1]
    ├── Seq Scan on posts (cost=0.00..64.00 rows=2400 width=24) [actual=6.245ms rows=2400 loops=1]
    └── Hash (cost=3.50..3.50 rows=100 width=16) [actual=0.421ms rows=100 loops=1]
        └── Seq Scan on users (cost=0.00..3.50 rows=100 width=16) [actual=0.198ms rows=100 loops=1]

Planning Time: 0.832 ms
Execution Time: 18.901 ms

Top 3 slowest nodes:
  #1  18.512 ms  Sort
  #2  14.901 ms  Sort → Hash Join
  #3  6.245 ms   Sort → Hash Join → Seq Scan
```

## Why

`pgAdmin`'s visual EXPLAIN is great but it's a desktop app. `explain.dalibo.com` and `explain.depesz.com` are great but you have to **upload your query plan**, which routinely contains sensitive table and column names. `pg-explain-viz` is a single ~3 MB binary that reads `EXPLAIN (FORMAT JSON)` from a file or stdin and renders the same tree, locally, with no network access.

Specifically:

- Parses both `EXPLAIN (FORMAT JSON)` and `EXPLAIN (ANALYZE, FORMAT JSON)`
- Indented Unicode tree with per-node cost / rows / width
- Under `ANALYZE`: shows `actual` time/rows/loops, flags nodes where `Actual Rows × Loops` is **≥2× over** or **≤2× under** the planner's `Plan Rows` (the #1 root cause of bad plans)
- Top-3 slowest nodes summarized at the bottom, ranked by `actual_time_ms × loops`
- `--format text|json|dot` — `dot` output renders to a real graph via Graphviz
- Honors `--no-color` and the `NO_COLOR` env var
- Exit codes: `0` success, `1` parse error, `2` bad args / I/O

## Install

```sh
git clone https://github.com/sen-ltd/pg-explain-viz
cd pg-explain-viz
cargo install --path .
```

Or run via Docker without installing Rust:

```sh
docker build -t pg-explain-viz .
docker run --rm -i pg-explain-viz - < my-explain.json
```

## Use

Pipe straight from `psql`:

```sh
psql -At -c "EXPLAIN (ANALYZE, FORMAT JSON) SELECT ..." | pg-explain-viz -
```

From a saved file:

```sh
pg-explain-viz query.json
```

Generate a Graphviz picture:

```sh
pg-explain-viz query.json --format dot | dot -Tpng -o plan.png
```

For machine consumption (CI, dashboards):

```sh
pg-explain-viz query.json --format json | jq '.slow_nodes'
```

## Misestimation hints

When `Actual Rows × Actual Loops` differs significantly from `Plan Rows`, the planner picked its strategy under wrong assumptions. `pg-explain-viz` highlights:

- **Red `[Nx under]`** — actual ≥ 2× estimate. The dangerous direction. Causes nested loops over surprisingly-large inputs and is usually fixed by `ANALYZE table`, more granular statistics, or a partial index.
- **Yellow `[Nx over]`** — actual ≤ 0.5× estimate. Less catastrophic; usually wastes memory on hash builds or bitmap heap scans.

The 2× threshold matches what `pgMustard` and similar tools use as the "raise an eyebrow" point.

## Limits / non-goals

- **Only `FORMAT JSON`**, not text/xml/yaml. JSON is the only format with a stable, machine-friendly shape.
- **No `(BUFFERS)` visualization**. Buffer hit/read counts are present in the JSON but not rendered.
- **No graphical tree** beyond the `--format dot` escape hatch. If you want a picture, pipe to `dot`.
- **No upload, no network, no telemetry**. That's the entire point.

## License

MIT

<!-- sen-publish:links -->
## Links

- 📝 記事: https://sen.ltd/portfolio/articles/pg-explain-viz/
- 📝 dev.to: https://dev.to/sendotltd/i-got-tired-of-pasting-explain-plans-into-web-tools-so-i-wrote-pg-explain-viz-5709
<!-- /sen-publish:links -->
