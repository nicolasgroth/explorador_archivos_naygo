# Naygo 0.5.7 — validación en vivo del lote visual

Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.

Lo que las pruebas automáticas (render sin pantalla) no pueden confirmar y hay que mirar en el PC real
con el build de `dist/`. Las capturas del antes y del después están en `target/agent-out/lote-visual/<tarea>/`.

## Estado al 2026-12-12

Nicolás instaló el `dist/` del 2026-12-12 sobre su versión anterior y confirmó:
- la instalación funcionó y la app se ve bien;
- las pestañas (sección del final) cierran, abren su menú y se separan;
- los menús, incluido «Más opciones de Windows…»: funciona completo, pero tarda más que el resto
  porque carga las extensiones instaladas;
- las pruebas rápidas de esta lista.

Queda pendiente la copia grande (barra de tareas, pausa, colores). Con esa validación se publicó
0.5.7.

## Actualización (hacer primero, sobre la instalación anterior)

- [ ] Al abrir, el título dice «<carpeta> — Naygo». Si antes habías elegido «Naygo + ruta», se respeta.
- [ ] Siguen iguales: la disposición de paneles, Ctrl+Alt+Z, el tema, los packs de íconos.
- [ ] Abrir un espacio de tareas guardado antes de actualizar: no aparece « *» ni «cambios sin guardar».
- [ ] Las reglas de vista previa que hubieras borrado no reaparecen.

## Barra de tareas y título

- [ ] Copia grande: el título avanza «N % · <carpeta> — Naygo» y el ícono de la barra de tareas se llena en verde.
- [ ] Pausar la copia → la barra pasa a amarillo. Con dos copias y solo una pausada, sigue verde.
- [ ] «Calculando…» de una carpeta grande → barra animada (indeterminada).
- [ ] Copia con un archivo que falla → rojo unos 3 s, luego nada; la CPU vuelve a reposo.
- [ ] Al terminar, la barra desaparece y el título queda sin porcentaje.
- [ ] Esconder Naygo en la bandeja durante una copia (sobre todo pausada o «Calculando…») y volver a
      mostrarlo: la barra recupera su estado. Lo mismo arrancando con `--tray`.
- [ ] Opcional: reiniciar explorer.exe durante una copia y anotar si el progreso vuelve (sin arreglo aún).
- [ ] Raíces en el título: `D:\`, `\\servidor\recurso`, una ruta larga `\\?\…`.

## Barra de ruta del panel

- [ ] Clic en cada carpeta del breadcrumb navega; clic derecho abre su menú.
- [ ] «…» abre las carpetas superiores y un clic en una fila **navega** (sin pantalla no se pudo probar).
- [ ] Clic en el espacio vacío a la derecha abre el editor; Esc cancela, Enter navega, ☆ y copiar siguen ahí.
- [ ] Panel angosto (tres o cuatro paneles): aparece «⋯» con Refrescar, Vista profunda y Editar ruta;
      con vista profunda activa, «⋯» queda marcado y sus puntos se ven en tema claro y oscuro.
- [ ] Copiar ruta: el ícono vuelve a su estado y sale «Ruta copiada al portapapeles».

## Archivos nuevos

- [ ] Copiar archivos a la carpeta del otro panel: aparece el punto junto al ícono, se lee en tema claro.
- [ ] Mouse sobre el punto (sin apretar) → «Nuevo · llegó hace N min». Al arrastrar no queda pegado.
- [ ] El punto desaparece a los 5 minutos.
- [ ] Copiar miles de archivos chicos a una carpeta abierta: la interfaz sigue fluida (antes de la
      revisión final esto podía ponerse lento).

## Propiedades

- [ ] Clic en la ruta larga la expande (hasta 6 líneas); otro clic la recoge; al cambiar de archivo vuelve a una línea.
- [ ] Mouse sobre un valor cortado → tooltip con el valor completo; ícono de copiar a la derecha → «Copiado al portapapeles».
- [ ] Recorrer archivos con el teclado con el mouse quieto sobre el panel: no queda un tooltip de otro archivo.
- [ ] Tooltip de Espacios se ve completo en varias líneas.

## Panel de operaciones

- [ ] Copia en curso: métricas en una línea, «Archivo N de M», carpeta del archivo actual, últimos terminados.
- [ ] Con «Saltar» activo en un conflicto, «Archivo N de M» avanza.
- [ ] Achicar el panel de alto: el historial sigue a la vista (al menos su encabezado y una fila) o hay señal de scroll.
- [ ] Plegar y desplegar «Historial reciente (N)».
- [ ] Tooltips de Pausar y Cancelar.

## Correcciones de estabilidad

- [ ] Expulsar un USB desde Naygo: la expulsión funciona y Naygo **no se cierra** (antes se caía).
- [ ] Pasar el mouse entre botones vecinos (☆, copiar, «⋯»; asa, maximizar, cerrar): cada uno muestra su tooltip.
- [ ] Maximizar o cerrar un panel con el mouse sobre un botón: no queda un tooltip huérfano.
- [ ] Pendientes de lotes anteriores: abrir archivos con el Shell, menú contextual nativo, copia a USB
      FAT32/exFAT, copiar `.git` dos veces con «Sobrescribir».

## Pestañas, deshacer y Papelera (agregado el 2026-12-12)

- [x] La «x» de una pestaña la cierra; un doble clic rápido no cierra también la siguiente.
- [x] Clic derecho en una pestaña: «Cerrar pestaña» y «Separar pestaña» funcionan.
- [ ] Arrastrar una pestaña por su asa de seis puntos a otro lugar del área de paneles.
- [ ] Tras elegir una pestaña con el mouse, ←/→ y Shift+F10 siguen funcionando en la barra.
- [ ] Mover a otro disco una carpeta con subcarpetas y deshacerlo: todo vuelve, y lo que ya había en
      el destino se queda.
- [ ] Mandar a la Papelera dos veces un archivo con el mismo nombre y deshacer la primera: vuelve
      esa versión, no la otra.
- [ ] Con la interfaz en inglés, una operación que ya no se puede deshacer muestra el motivo en inglés
      en el historial.
