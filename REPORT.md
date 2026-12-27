# Reporte: `Tray.Menu` siempre falla por la firma de `GetLayout` (menús contextuales del tray no abren)

## Resumen

El click derecho sobre un ícono del tray no abre ningún menú, ni en XP ni
en Ambxst sobre AXTML (Rust). El punto común de ambos shells es este
daemon: `Tray.Menu` devuelve **siempre** un error de firma D-Bus, así que
los shells caen al fallback `Tray.ContextMenu`, que responde `"ok"` pero
no dibuja nada (cada shell renderiza el menú desde el layout que debería
devolver `Tray.Menu`). AXTML no requirió cambios: no se encontró evidencia
de fallo en su entrega de botón derecho/`contextmenu`; el error del daemon
explica el síntoma completo en los dos shells.

La causa está en `crates/axctl-tray/src/dbus.rs`, función `menu()`: la
llamada a `com.canonical.dbusmenu.GetLayout` deserializa la respuesta como
`Option<(u32, OwnedVariant)>`, es decir que espera la firma `(uv)`. Los
servidores DBusMenu reales (medido sobre openrgb, `:1.49`, `/MenuBar`)
responden `(u(ia{sv}av))`: revisión `u32` más un nodo raíz como struct
único `(i32 id, a{sv} propiedades, av hijos)`. zbus rechaza la respuesta
antes de entregar el layout, en el 100 % de las llamadas.

## Evidencia

Consultas directas al socket IPC de axctl, sin AXTML de por medio:

- `Tray.List` devuelve el ítem de openrgb **con** campo `"menu": "/MenuBar"`,
  así que XP y Ambxst toman la ruta `Tray.Menu` (no el fallback nativo).
- `Tray.Menu {"id": ":1.49/StatusNotifierItem"}` →
  `{"error": "Signature mismatch: got \`(u(ia{sv}av))\`, expected \`(uv)\`"}`.
- `Tray.ContextMenu {"id": ..., "x": 960, "y": 540}` →
  `{"result": "ok"}`, sin menú visible en pantalla (captura posterior):
  el daemon no dibuja menús nativos; solo los shells pueden hacerlo con
  los datos de `Tray.Menu`.

Dato extra de un intento de arreglo descartado (no aplicado al árbol):
tipar el segundo campo como `Vec<(i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>)>`
dio el error inverso, `expected \`(ua(ia{sv}av))\``, contra el mismo
`got \`(u(ia{sv}av))\``. Es decir, esta app devuelve el nodo raíz como
struct **único**, no como array; el tipo correcto es la tupla única.

El resto de la maquinaria ya está preparada para ese formato:
`parse_menu_node`/`menu_children` en `crates/axctl-tray/src/conversions.rs`
parsean exactamente un struct de 3 campos con hijos `av`. El problema es
solo el tipo declarado en la llamada (`dbus.rs`, `menu()`, líneas
~997-1005 en el momento de medir).

Observación menor en la misma función: `AboutToShow` se llama con
`&(0i32,)`, pero la spec de `com.canonical.dbusmenu` declara
`AboutToShow(in u id)` → `(b)`. Hoy el resultado se ignora (`let _ = _about`),
así que no explica el síntoma, pero conviene `0u32` al arreglar.

## Comparación con la versión Go

En Go (`pkg/tray/api.go`, `Service.Menu`, antes de retirar las fuentes Go):
`var layout menuNode` y `call.Store(&revision, &layout)` — el segundo
campo se deserializaba como **struct único**, igual que el fake
`fakeDBusMenu.GetLayout(...) (uint32, menuNode, *dbus.Error)` de
`pkg/tray/service_test.go`. El port a zbus cambió la forma a
`(u32, OwnedVariant)` y rompió el handshake de firmas.

Nota: la spec de DBusMenu describe el layout como `a(ia{sv}av)` con un
único nodo raíz; godbus aceptaba el struct único porque el tipo destino
era `menuNode`. Si se quiere robustez ante ambas formas, se puede
deserializar el segundo campo como variante genérica desde el mensaje
crudo y despachar por su firma (struct vs array). El mínimo viable,
equivalente a Go, es la tupla única.

## Fix sugerido (no aplicado; iterar por separado)

En `crates/axctl-tray/src/dbus.rs`, función `menu()`:

```rust
type LayoutTuple = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);
let result: Option<(u32, LayoutTuple)> =
    call_no_autostart(&proxy, "GetLayout", &(0i32, -1i32, Vec::<String>::new())).await?;
// ...
let (_id, _properties, children) = layout_tuple;
Ok((revision, menu_children(&children)))
```

Y `AboutToShow` con `&(0u32,)`. Si `parse_menu_node` queda sin uso en
`dbus.rs`, quitarlo del import (en `conversions.rs` se sigue usando
internamente).

## Verificación tras el arreglo

1. Directo por IPC: `Tray.Menu` sobre el ítem de openrgb debe devolver
   `result` con `revision` e `items` no vacíos, sin `error`.
2. En XP bajo AXTML: click derecho sobre el ícono del tray → menú
   contextual visible. Igual en Ambxst (tray pill).
3. `dbus-run-session -- cargo test -p axctl-tray`.
