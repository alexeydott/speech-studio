# REST port contract

## Voices

| Method | Path | Contract |
| --- | --- | --- |
| GET | `/voices/catalog` | Returns the catalog `revision` and entries tagged with that revision. |
| POST | `/voices/get` | Accepts `{ "name": string, "revision"?: string }`. `revision` is optional for existing clients. If a supplied revision is stale, the response includes `refresh_catalog: true` and leaves installed files unchanged. |
