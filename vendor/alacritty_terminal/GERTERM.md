# alacritty_terminal 0.26.0 (vendorizado para GerTerm)

Copia sin cambios de https://crates.io/crates/alacritty_terminal/0.26.0
(Apache-2.0, ver LICENSE-APACHE), salvo:

- `src/grid/storage.rs`: `MAX_CACHE_SIZE` 1_000 → 64.

  `Storage::initialize` reserva `max(filas_pedidas, MAX_CACHE_SIZE)` filas y
  las inicializa todas. Con 1_000, la primera línea que entra al scrollback
  costaba ~2,25 MB por pane (medido con `heap`: 27 411 filas de ~2,27 KB con
  10 agentes, cuando el grid usaba ~3 000). Con 64, el costo inicial es de
  ~150 KB y el crecimiento sigue siendo amortizado.

Para actualizar: copiar la nueva versión desde el registro de cargo y volver a
aplicar el cambio anterior.
