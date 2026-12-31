# ¿Quién usa este archivo?

Diseño del 30 de diciembre de 2026. **Estado: aprobado por Nicolás el 31 de diciembre de 2026.** Plan:
`docs/superpowers/plans/2026-12-31-archivo-en-uso.md`.

Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
SPDX-License-Identifier: MIT

## 1. Qué es y para qué

Cuando borrar, mover, renombrar o copiar encima falla porque otro programa tiene el archivo, Naygo
dice cuál es, para poder cerrarlo y repetir. Solo informa: nunca cierra programas.

Hoy no se nombra a nadie. El motor muestra el texto de Windows («…being used by another process.
(os error 32)») y la Papelera, un código: `DeleteItem falló (0x80270027)`.

## 2. Lo medido en este equipo

Windows 10 19045, sin administrador, con otras compilaciones corriendo.

| Caso | Error de la operación | Restart Manager |
|---|---|---|
| Archivo abierto por un proceso del usuario | 32; Papelera `0x80270027` | nombre y PID |
| Reemplazar por renombre un archivo abierto | **5** (acceso denegado) | nombre y PID |
| Borrar un `.exe` que está corriendo | **5** | nombre y PID |
| Archivo tomado por un servicio (LocalSystem) | no se probó la operación | nombre del servicio, sin administrador |
| Archivo protegido (`System.evtx`, `config\SYSTEM`) | no se probó la operación | error 5: no se sabe |
| Carpeta con un archivo abierto adentro | 5; Papelera `0x80270028` | error 5 si se le pasa la carpeta |
| Carpeta de trabajo de un proceso (una terminal) | 32; Papelera `0x80270027` | error 5 |

- **Tiempo:** entre 0,06 y 0,8 s por consulta, con un caso de 3 s. Casi no depende de cuántos
  archivos lleva: 1000 en una consulta tardaron 0,66 s.
- Una consulta con varios archivos dice qué programas hay, pero no cuál tiene cada archivo.
- Devuelve nombres legibles («Windows Explorer», «ASUS Com Service»); si el programa no declara
  uno, el del `.exe`.
- Informa quién **tiene abierto** el archivo, no quién impide la operación.

## 3. Comportamiento

- La falla aparece de inmediato, como hoy. El nombre se agrega cuando llega.
- Se consulta al terminar la operación y solo por fallas con código 5, 32 o 33 y sus equivalentes
  de la Papelera.
- Con código 32 o 33 el detalle pasa a «En uso por X. Ciérralo y vuelve a intentarlo.» Con código 5
  se conserva el texto de Windows y se agrega «Lo tiene abierto X»: la causa puede ser un permiso.
- Hasta 10 fallas, una consulta por archivo. Con más, una sola consulta por el conjunto (tope de
  1000 archivos) y el nombre aparece solo en la fila del historial.
- Carpeta: se consultan los archivos que contiene, con el mismo tope.
- Varios procesos del mismo programa cuentan como uno. Se nombran hasta 3 y «y N más».
- Los servicios se marcan «(servicio)». Si aparece uno, se vuelve a preguntar medio segundo después
  y solo se nombra a quien siga ahí: el antivirus abre cada archivo un instante para revisarlo.
- Naygo no se nombra a sí mismo: su vista previa puede tener el archivo abierto sin ser la causa.
- Sin respuesta, con error, en rutas de red o fuera de Windows: el mensaje queda como hoy.

## 4. Aspecto

- **Fila del historial:** la segunda línea ya tiene el enlace «Revisar fallidos…»; se le agrega
  « · En uso por Microsoft Word». No cambia el alto.
- **«Elementos de la operación»:** cambia el texto del motivo bajo cada archivo fallido.
- Sin diálogos ni botones nuevos.

## 5. Cómo se construye

- `core`: reconocer el código de la falla y armar la lista por consultar. Puro, con pruebas.
- `platform/file_users.rs`: Restart Manager. Recibe rutas y un `CancellationToken`. Cierra siempre
  la sesión; `RmCancelCurrentTask` corta una consulta en curso.
- `ui-slint/ops_ctrl`: un worker por operación fallida y un canal que se lee en el tick. Cerrar
  Naygo o descartar la operación lo cancela.
- El resultado vive aparte del resumen: no toca el registro para retomar ni el reintento.
- Textos por clave en los 10 idiomas.

Pruebas: un proceso hijo toma el archivo a propósito (abierto, `.exe` corriendo, dentro de una
carpeta), archivo libre, ruta de red sin consulta, cancelación, y textos en la interfaz.

## 6. Alternativas

- **Restart Manager (elegida):** documentada, sin administrador, da nombres.
- **`NtQueryInformationFile` (clase 47):** también ve quién tiene abierta una carpeta, como una
  terminal parada en ella. Microsoft la reserva para uso del sistema y nombra a quien solo mira:
  para el Escritorio devolvió Explorer y PowerToys.
- **Recorrer los handles de todo el sistema:** lento, no documentado y pide administrador para ver
  los procesos ajenos.

## 7. Lo que no cubre

- Una terminal u otro programa **parado en la carpeta**, sin archivos abiertos: queda como hoy.
- Archivos que ni siquiera se pueden consultar sin administrador.
- «Reintentar» sigue existiendo solo para copiar y mover. Borrar y renombrar se repiten a mano.
