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
