# Reporte: tormenta de `Event.ApplicationsChanged` en el watcher de aplicaciones (Rust)

## Resumen

El daemon Rust emite `Event.ApplicationsChanged` de forma continua, unas
**6 veces por segundo**, aunque no haya cambios reales en el catálogo de
aplicaciones. La causa probable es el watcher de
`crates/axctl-applications/src/catalog.rs` (`start_watching`): reacciona a
**cualquier** evento de `notify` sin filtrar por tipo, y el propio refresco
del catálogo lee los `.desktop` de los directorios vigilados, lo que genera
nuevos eventos de acceso/apertura y retroalimenta el bucle con el debounce
de 150 ms.

Esto **no** es una incompatibilidad del listado de aplicaciones: consultas
como `Application.List`, `Application.Top {limit:0}`, `Application.Search` e
`Icon.ResolveMany` responden correctamente (159 entradas en la máquina
donde se midió, vía CLI, IPC directo y a través de consumidores intermedios).
El problema es solo la frecuencia de emisión del evento.

## Evidencia

Suscripción a `System.Subscribe` sobre el socket de axctl, conteo por
ventanas de 5 s, sin otras llamadas:

```
per-5s buckets: {0: 30, 1: 30, 2: 30, 3: 30, 4: 30, 5: 1}
revision range: (1255, 1405)  total: 151 en 25 s
```

30 eventos por ventana de 5 s de forma sostenida = un evento cada ~166 ms,
compatible con un bucle autocontenido: evento → debounce de 150 ms →
`catalog.refresh()` (lee los `.desktop`) → nuevos eventos de
lectura/apertura → evento…

El código implicado es `crates/axctl-applications/src/catalog.rs`,
`Catalog::start_watching` (líneas ~320-370):

- Crea el watcher con `notify::recommended_watcher` y la configuración por
  defecto, sin `event_kind_mask`.
- Acepta cualquier `Ok(_event)` del canal: solo reinicia el deadline de
  150 ms, sin distinguir `EventKind`.
- Al vencer el deadline llama `catalog.refresh()` y luego `on_change`
  incondicionalmente (no compara si el catálogo cambió de verdad).

Y en `crates/axctl/src/main.rs` (~líneas 585-600) cada `on_change` incrementa
la revisión atómica y hace broadcast de `Event.ApplicationsChanged` a todos
los suscriptores.

## Comparación con la versión Go

En `main`, la versión Go (`pkg/applications/catalog.go`,
`Catalog.StartWatching`) tiene la misma estructura (watcher + debounce de
150 ms + `Refresh` + `onChange`), pero usaba `fsnotify`, cuyo watch en Linux
no incluye eventos de acceso/apertura (`IN_ACCESS`/`IN_OPEN`/
`IN_CLOSE_NOWRITE`), así que leer los `.desktop` durante el refresco no
retroalimentaba el bucle. Con `notify` (v9, según `Cargo.lock`) y su
configuración por defecto, esos eventos de acceso sí llegan, y al no
filtrarlos se produce la tormenta.

## Impacto en consumidores

Un consumidor que solo consulta bajo demanda (`Application.List` al abrir
una ventana) no nota nada. Un consumidor que recarga al recibir el evento
sí: fue el caso de Ambxst, donde cada evento relanzaba una carga completa
(`Application.Top` + `Icon.ResolveMany`) y el guard por serial descartaba
la carga anterior junto con su callback, por lo que el listado del launcher
quedaba vacío. Ambxst ya se defendió del lado consumidor (coalescido de
cargas en vuelo + throttle de 1 s entre reloads por evento), así que el
síntoma está mitigado ahí; pero cualquier otro consumidor que reaccione a
`ApplicationsChanged` seguirá recibiendo ~6 eventos/s sin cambios reales.

## Arreglo sugerido

En `Catalog::start_watching`, en `crates/axctl-applications/src/catalog.rs`:

1. **Filtrar por tipo de evento**: ignorar `EventKind::Access(_)` (incluye
   `Open` y `Close(Read)`) y reaccionar solo a cambios con efecto en el
   catálogo: `Modify`, `Create`, `Remove`, `Rename`. O bien configurar el
   watcher con un `EventKindMask` restringido a esos tipos en vez de la
   configuración por defecto de `recommended_watcher`.
2. **Emitir solo si el catálogo cambió**: tras `refresh()`, comparar las
   entradas resultantes con las anteriores (o su huella: ids + mtimes) y
   llamar `on_change` únicamente si hay diferencias. Esto rompe cualquier
   retroalimentación residual aunque algún evento espurio llegue.
3. Opcional: al ignorar eventos `Access`, el refresco ya no se
   auto-dispara; conviene aun así mantener el debounce de 150 ms.

## Verificación tras el arreglo

Repetir la medición: suscribirse con `System.Subscribe` y contar
`Event.ApplicationsChanged` durante 25 s en reposo. Esperado: 0 eventos sin
cambios en disco. Y como control positivo: crear/modificar un `.desktop` en
`~/.local/share/applications` debe producir exactamente un evento (tras el
debounce) y el nuevo contenido debe verse vía `Application.List`.

## Nota menor (observada de paso, no parte de este bug)

La serialización Rust de `Entry` emite `generic_name` y `try_exec`
(snake_case) mientras que la documentación IPC (`axctl docs ipc-api`,
tipo `Entry`) describe `genericName` y `tryExec` en camelCase, como hacía
la versión Go. El resto de campos (`notShowIn`, `startupWMClass`,
`mimeTypes`, `workingDirectory`, `dbusActivatable`) sí va en camelCase.
Ambxst no consume esos dos campos, así que no afectó a este incidente;
se deja anotado por si se quiere unificar el contrato.

---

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
