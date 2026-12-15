# Naygo 0.5.8 — validación en vivo antes de publicar

Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.

Lo que las pruebas automáticas no pueden confirmar y hay que mirar en el PC real con el build de
`dist/` (instalador o portable, etiquetado todavía como 0.5.7). Cubre lo fusionado en `main` desde
0.5.7: la barra de ruta (PR #10) y los lotes de integridad A, B y C (PR #11, #12 y #13).

Conviene trabajar en una carpeta de pruebas (por ejemplo `D:\pruebas-naygo\`) con archivos que se
puedan perder. Marca cada punto con `[x]`, o anota al lado lo que viste si algo falla.

## Actualización (hacer primero, sobre la instalación actual)

- [ ] Instalar el `dist/` encima de la versión instalada: se conservan la disposición de paneles, el
      tema, los packs de íconos y Ctrl+Alt+Z.
- [ ] Configuración → Operaciones muestra el interruptor nuevo «Verificar después de copiar», apagado.

## Barra de ruta y «Menú de Windows» (PR #10)

- [ ] Marcar dos o tres archivos y pulsar el botón de cuatro cuadros: el menú de Windows es el de
      esos archivos y se abre justo bajo el botón.
- [ ] Sin nada marcado: el menú es el de la carpeta del panel.
- [ ] En vista profunda, con archivos de subcarpetas distintas: aparece el aviso «El menú de Windows
      requiere elementos de una misma carpeta.».
- [ ] Clic derecho → «Más opciones de Windows…»: el menú aparece donde se hizo el clic (también con
      escala de 125 % o 150 %).
- [ ] Achicar un panel de a poco: los botones de los extremos siguen visibles y la ruta cede el ancho.

## Lote A: ZIP, sincronizar y cola (PR #11)

- [ ] Extraer un ZIP sobre una carpeta que ya tiene un archivo con el mismo nombre: el aviso dice
      «Extraer» y muestra tamaño y fecha de la entrada del ZIP. Elegir Sobrescribir y cancelar a
      mitad: el archivo original sigue intacto.
- [ ] Sincronizar una carpeta con su carpeta padre: aviso de carpetas anidadas, sin acciones.
- [ ] Con las operaciones en modo «En cola» (Configuración), lanzar una copia larga y luego otra;
      cancelar la segunda mientras espera: nunca arranca.
- [ ] El panel de Operaciones muestra el verbo e ícono reales al renombrar, crear, comprimir y extraer.

## Lote B: Deshacer (PR #12)

- [ ] Copiar una carpeta y Ctrl+Z: la carpeta copiada va a la Papelera como un solo elemento.
- [ ] Copiar un archivo, editarlo en el destino y Ctrl+Z: el archivo editado se queda y el aviso
      explica que se modificó.
- [ ] Mover un archivo a una carpeta donde ya existe uno igual, elegir «Renombrar el existente» y
      Ctrl+Z: el movido vuelve a su origen y el existente recupera su nombre.
- [ ] Renombrar una carpeta (F2) y Ctrl+Z: vuelve a su nombre.
- [ ] Con dos operaciones hechas, la última imposible de deshacer (por ejemplo, borraste lo copiado):
      Ctrl+Z avisa el motivo y NO deshace la anterior.
- [ ] Historial: las filas dicen «Comprobando…» un instante y luego quedan disponibles o bloqueadas
      con su motivo; mientras se deshace, «Deshaciendo…» con el botón deshabilitado. Revisar que el
      texto quepa en el botón (también en alemán).
- [ ] Al terminar un deshacer, los paneles muestran lo que volvió sin tener que refrescar.
- [ ] Extraer un ZIP grande y cancelar a mitad: Ctrl+Z quita lo que alcanzó a extraerse.
- [ ] En una carpeta de OneDrive o Dropbox: copiar una carpeta y Ctrl+Z. Debe irse a la Papelera
      normalmente (no decir que «se modificó»).

## Lote C: pestañas, sincronizar y verificar (PR #13)

- [ ] Cerrar dos pestañas de un grupo y pulsar Ctrl+Shift+W dos veces: vuelven en orden inverso,
      con su ruta, vista y orden. Ctrl+Shift+T sigue agregando un panel.
- [ ] Menú contextual de una pestaña: «Reabrir pestaña cerrada» aparece atenuado si no hay nada
      que reabrir. En la paleta (Ctrl+P) la acción aparece solo cuando hay algo.
- [ ] Sincronizar con tres paneles abiertos: el diálogo muestra Origen y Destino con sus rutas; el
      desplegable cambia el destino y «⇄» invierte el sentido, y la comparación se recalcula. Revisar
      que el desplegable se vea bien dentro del diálogo.
- [ ] Encender «Verificar después de copiar» y copiar un archivo grande: el panel de Operaciones
      muestra «verificando…» al final de cada archivo y la copia termina bien.
- [ ] Con el ajuste encendido, mover un archivo grande a otro disco: se borra el origen solo al
      terminar la verificación.

## Opcionales (siguen abiertos en el BACKLOG §1)

Copia a un USB FAT32/exFAT de un archivo descargado de internet, tamaño de carpeta en OneDrive,
resaltado de cambios en vivo y abrir archivos con la aplicación destino cerrada.

## Resultado

2026-12-15: Nicolás validó la lista con el `dist/` del 2026-12-15 (lote C incluido) y dio el OK:
todo funcionó. Con esa validación se publicó 0.5.8.
