# Barra de herramientas y ventana de Configuración

Diseño del 30 de diciembre de 2026. **Estado: aprobado por Nicolás el 31 de diciembre de
2026.** Están implementados los PR 1, 2 y 3; falta la barra vertical (PR 4).

Copyright (c) 2026 Nicolás Groth <ngroth@gmail.com>. ISGroth.
SPDX-License-Identifier: MIT

Cómo leerlo: **[N]** lo pidió Nicolás. **[M]** estaba en la maqueta que aprobó. **[P]** es una
decisión nueva de este documento, para que la revise.

## 1. Qué es y para qué

- **Barra:** discos y Configurar siempre a la derecha, el medio vacío y el resto a la izquierda. [N]
- **Configuración:** la misma ventana, ordenada y fácil de recorrer, **sin perder ninguna opción**. [N]

### Reglas

- La velocidad manda sobre lo visual: solo se construye la sección abierta y no hay animaciones
  nuevas.
- El renderer por software no dibuja sombras ni recorta con esquinas redondeadas: solo fondos planos
  y bordes.
- El hilo de UI no hace I/O.
- Todo texto va por clave, traducido en los 10 idiomas.
- Las opciones guardadas siguen valiendo: no cambia el formato de la configuración.

### Lo que no entra

- Sonido al terminar, tamaño y color de los íconos, barra abajo, densidad «Amplia», destino de
  pegado y engranaje 3D. [M]
- Orden personalizable de los botones de la barra: hoy no existe.
- Ícono de Extensiones en la barra. Se evalúa cuando existan paneles de extensiones. [M]

## 2. Alternativas

**Configuración**

| Alternativa | Costo | A cambio |
|---|---|---|
| **Adaptada (elegida)** | Medio | Aspecto nuevo con las opciones reales y mejor agrupadas |
| Solo estilo | Bajo | Se ve mejor, pero se busca igual que hoy |
| Literal | Alto | Pierde opciones reales y suma funciones que Naygo no tiene |

**Barra**

| Alternativa | Costo | A cambio |
|---|---|---|
| **A (elegida):** a la derecha Refrescar, discos y Configurar | Bajo | No mueve los botones de uso frecuente |
| B: también Buscar, Layouts y Espacios a la derecha | Bajo | Izquierda más corta, pero cambia de lugar tres botones habituales |

## 3. Barra horizontal

**Izquierda:** navegar · buscar y ver · paneles, Layouts y Espacios · crear.
**Medio:** hueco elástico.
**Derecha:** Refrescar, discos y Configurar al extremo.

### Plegado

Hoy la barra pasa de completa a compacta de una vez: con cuatro discos y solo íconos, bajo 937 px se
esconden paneles, crear, discos y Configurar. Ahora se usa el primer paso que quepa:

1. Todo, con texto si el usuario lo eligió.
2. Sin texto.
3. Los discos se reducen de a uno, hasta cuatro. El resto va a un botón «+N».
4. Paneles y crear pasan a «⋯». Los discos se siguen reduciendo hasta quedar en un solo botón con el
   total.
5. Layouts y Espacios también pasan a «⋯».

- Configurar, Refrescar, navegar, y buscar y ver **nunca se esconden**. [M]
- «+N» abre una lista con ícono, letra, ocupación y «Expulsar» en las unidades extraíbles. Lleva un
  punto rojo si alguno de los discos guardados tiene poco espacio. [M]
- «⋯» contiene solo lo que está escondido en ese momento. Refrescar, discos y Configurar salen de
  ese menú, porque ya se ven en la barra. [P]
- Los discos visibles son los primeros en el orden de hoy; no cambian de lugar según el uso. [P]
- Quitar el texto por falta de espacio no cambia la preferencia guardada. [P]

### Cómo se construye

- La decisión es una función pura en `core` (`toolbar_fit`): recibe los anchos y el espacio, y
  devuelve si hay texto, cuántos discos se ven y qué grupos van a «⋯». Es el mismo esquema de
  `breadcrumb_fit`.
- Cada botón informa su ancho con y sin texto, sin depender del paso actual. Así la barra no puede
  oscilar entre dos pasos.
- Reemplaza a `toolbar-compact` y `toolbar-wide-need`.

## 4. Ventana de Configuración

### Estructura [M]

- **Menú lateral** con íconos y tres grupos. Abajo, «Acerca de» y la versión. En una ventana angosta
  quedan solo los íconos, con su nombre en el tooltip.
- **Encabezado fijo** con el título de la sección y el buscador.
- **Contenido** en grupos con borde: etiqueta y «?» a la izquierda, control a la derecha.
- **Listas largas** (atajos, reglas de vista previa, íconos por objeto) con filtro y scroll propio.

### Dónde queda cada opción

En **negrita**, las que cambian de sección.

| Sección | Grupos y opciones |
|---|---|
| General | *Paneles:* mostrar «..», tamaños sin subcarpetas, **elementos nuevos al final**, **carpeta de inicio**, tabla predeterminada. *Barra y discos:* solo íconos, posición de la barra, ocupación de discos, aviso de poco espacio. *Ventana e inicio:* título, iniciar con Windows, iniciar minimizado, **ícono en la bandeja**, **cerrar a la bandeja**. *Idioma* |
| Apariencia | *Tema:* muestra en vivo, miniaturas, personalizar, editor completo. *Fuentes:* interfaz, listados, texto y código. *Listado:* densidad, formato de fecha, formato de tamaño |
| Íconos | Set, **íconos de archivo del sistema**, íconos por objeto, imágenes propias, importar, exportar, restaurar |
| Previsualización | *Rendimiento:* modo económico, límite de texto, límite de imagen, resaltado automático. *Reglas* por extensión |
| Operaciones | *Copiar y mover:* en cola o en paralelo, verificar. *Confirmaciones:* papelera, soltar, soltar desde fuera, omitir en la sesión. *Progreso:* **dónde se muestra**, resumen, ocultar solo, animaciones |
| Pegado | *Texto:* confirmar, nombre, extensión. *Imagen:* nombre, formato, calidad JPG |
| Atajos | **Atajo global**, tabla de atajos, restablecer uno o todos |
| Extensiones | La página actual, solo en las compilaciones que la incluyen |
| Importar / Exportar | Idioma, temas, íconos y configuración |
| Avanzado | Bajo consumo, límites de recientes y frecuentes, pie de panel, **carpeta de configuración**, restablecer todo |
| Acerca de | La página actual |

Los índices internos de sección no cambian (`cat = 8` sigue siendo «Acerca de»), porque otras partes
de Naygo abren la ventana en una sección concreta.

Cinco valores guardados no tienen control en la ventana de hoy y siguen igual, sin control nuevo:
estilo y color de los íconos de la barra, duración del destacado de archivos nuevos, modo de ancho de
columnas y tamaño de la caché de carpetas. [P]

### Colores

- Salen de los campos que ya tiene cada tema, así sirven también para los temas del usuario. El fondo
  usa el más oscuro entre `panel_bg` y `row_bg`, los grupos el más claro y el menú `toolbar_bg`.
- La sección activa mezcla un 16 % del acento sobre el fondo del menú.
- El cálculo va en `core`, junto al contraste, y mantiene al menos 4,5:1 en los textos.

### Temas

- Los 15 temas de fábrica aparecen como miniaturas, primero los oscuros; después, los del usuario.
- «Personalizar» actúa sobre el tema activo. Si es del usuario, ahí mismo aparecen «Editar» y
  «Eliminar». [P]

### Buscador

- Busca en etiqueta, ayuda, grupo y valores, sin distinguir mayúsculas ni tildes. [M]
- Cada resultado dice su sección. Al elegirlo, abre la sección, baja hasta la opción y la destaca. [M]
- Funciona completo con el teclado: flechas, Intro y Esc. [P]

### Restaurar una sección

- Al final de cada sección con valores propios. Afecta solo a esa sección. [M]
- «Deshacer» aparece después de restaurar y dura hasta cambiar otra opción, cambiar de sección o
  cerrar la ventana. [P]
- Iniciar con Windows y el atajo global quedan fuera. [M]
- **El idioma también queda fuera:** cambiarlo de golpe dejaría la ventana en otro idioma. [P]
- No borra temas, íconos propios, reglas de vista previa ni la tabla guardada: son datos del
  usuario. [P]

## 5. Barra vertical

«Posición de la barra: al costado» ya existe en Configuración, pero hoy no tiene efecto. Se
implementa. [M]

- Columna de 40 px a la izquierda, solo con íconos. Discos y Configurar abajo.
- Usa el mismo plegado, medido en alto.
- Los menús y tooltips se abren a la derecha del botón.
- Quien ya tenía guardado «al costado» verá la barra moverse al actualizar. El CHANGELOG lo avisa. [P]

## 6. Entrega

Cuatro PR, en orden. Cada uno deja Naygo completo y con su versión de prueba. Nicolás decide cuándo
se fusiona cada uno.

| PR | Contenido | Tamaño |
|---|---|---|
| 1 | Barra horizontal y plegado | Chico |
| 2 | Configuración: estilo, grupos y reubicaciones, con el archivo dividido por sección | Grande |
| 3 | Buscador que lleva a la opción y restaurar por sección | Mediano |
| 4 | Barra vertical | Mediano |

El PR 1 puede partir de inmediato. El PR 2 espera a que se fusione el
[PR 33](https://github.com/nicolasgroth/explorador_archivos_naygo/pull/33), porque ambos tocan los textos y las acciones
de Configuración.

## 7. Cómo se comprueba

- **Barra:** pruebas de la función de plegado (sin discos, uno, cuatro, seis y catorce; cada ancho de
  300 a 2400 px) y pruebas de dibujo que confirmen que nada se corta y que Configurar siempre se ve.
- **Ninguna opción perdida:** una prueba con la lista de opciones de hoy falla si alguna deja de
  estar en la ventana. Se escribe **antes** de mover nada.
- **Contraste:** los 15 temas, en todas las superficies nuevas.
- **Buscador:** cada opción se encuentra por su nombre en los 10 idiomas.
- **Restaurar:** solo cambia su sección, y «Deshacer» devuelve los valores anteriores.
- **En vivo:** una copia aparte de Naygo en Windows, sin tocar la instalada.
- En cada PR: pruebas completas, clippy, fmt, guía de usuario, CHANGELOG y backlog.

## 8. Lo que queda a criterio de quien lo construye

Nombres internos, división exacta de archivos, medidas de pocos píxeles y orden de los commits,
mientras se respete la maqueta aprobada.
