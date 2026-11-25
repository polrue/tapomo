# Tapomo — Diseño de XP, retos, logros y atajos

> Propuesta del 13-10-2026, **aprobada por Pol el 14-10-2026**. Implementado en la 0.3.2 (núcleo en `crates/tapomo-core/src/xp.rs`, registro en `src-tauri/src/xp.rs`).
> Sustituye a los números provisionales de `roadmap.md` §0.3.2.

## Principios

1. **Constancia antes que volumen.** Quien escribe mucho sube algo más rápido, pero no 8 veces más rápido. Por eso escribir tiene rendimiento decreciente y tope diario.
2. **Nada se pierde nunca.** Ni XP, ni niveles, ni ligas, ni niveles de atajos.
3. **Nada se puede farmear.** Toda fuente tiene tope diario o se da una sola vez.
4. **Todo es local** y se guarda como `xp_events(ts, kind, amount)`, sin texto ni teclas.
5. **Siempre en positivo.** No hay retos fallados: los que no se hacen desaparecen a medianoche sin aviso.

## Fuentes de XP

| Fuente | XP | Tope | Notas |
|---|---|---|---|
| Escribir | 1 por cada 100 caracteres hasta 10.000; después, 1 por cada 500 | **150/día** | Solo caracteres dentro de ráfagas |
| Objetivo diario cumplido | +30 | 1/día | |
| Días seguidos | +2 por día de racha | **+20/día** | Pequeño a propósito: perder la racha no duele en la XP |
| Récord personal | +10 | 2/día | Pico de 10 s, mejor racha sin borrar |
| Reto del día | +15 cada uno | 3/día | Ver más abajo |
| Pleno (los 3 retos) | +15 | 1/día | |
| Atajos, fase A (contador) | 1 por cada 10 atajos | **10/día** | |
| Atajos, fase B (niveles) | +5 / +10 / +15 / +25 | Una vez por atajo y nivel | Ver «Atajos» |
| Logro | +25 bronce / +50 plata / +100 oro | Una vez | |
| Lección del camino, medalla nueva (1.2.0) | +20 bronce (Inicial) / +30 plata (Intermedio) / +40 oro (Difícil) | Una vez por lección, nivel y teclado | Ver «Niveles de las lecciones» |
| Lección del camino, 3 ★ por primera vez en un nivel | +10 | Una vez por lección, nivel y teclado | Se suma a la medalla si llegan a la vez |
| Lección del camino, repetición | +5 | **100/día** de repeticiones | Una vuelta que no consigue nada nuevo |
| Otros ejercicios (biblioteca, pangramas, sprint, dedos, práctica) | +10, más +10 con un 95 % de precisión la primera vez | **100/día** (el mismo tope) | La regla de la 0.4, sin niveles |

Un día normal da unos **200 XP**: algo más de la mitad viene de escribir y el resto de los hábitos.

**Cambios respecto al borrador del roadmap:**
- El objetivo diario sube de +20 a +30, porque es el hábito central.
- La racha baja de +5 (máx. 50) a +2 (máx. 20). Con +50, romper la racha costaba más que un día entero de escritura de un usuario ligero, y eso se siente como un castigo.
- Escribir ya tiene tope.

## Objetivo diario

El objetivo son **minutos activos escribiendo** (la suma de las ráfagas; las lecciones cuentan mientras el ajuste «Las lecciones cuentan para el objetivo» esté activado, que es lo normal). Opciones: **Automático (recomendado)**, 5, 10, 20, 30 minutos o sin objetivo.

- **Quién empieza en automático** (desde 2026-11-10, pensado para quien escribe despacio y para niños): las instalaciones nuevas, es decir, sin ninguna ráfaga ni lección al migrar. Quien ya tenía historial conserva su objetivo manual y puede cambiar a automático cuando quiera (se queda con el objetivo que tenía, o con 10 si estaba desactivado).
- **Automático**: empieza en **10 min** y se reevalúa **una vez por semana**, en la primera lectura de una semana nueva (semanas de lunes a domingo), mirando la semana anterior. **Días activos** = días con algún minuto de objetivo. Con al menos **3 días activos**: si el **80 % o más** de ellos cumplió el objetivo de ese día, sube **+5 min** (máximo 30); si **menos del 50 %**, baja **−5 min** (mínimo 5); en medio, se queda igual. Con menos de 3 días activos no cambia. Los valores van de 5 en 5, así que 15 y 25 son válidos en automático. Con «Descansar los fines de semana», sábado y domingo no cuentan: ni son días activos ni son fallos.
- **El pasado no se reescribe.** Cada cambio de objetivo (los del automático y los manuales de Ajustes) se anota en un historial `goal_history` (ajuste en la base de datos: pares `día:minutos`, p. ej. `0:20,20400:10`). Cada día se juzga con **el objetivo que tenía ese día**; los días anteriores a la primera anotación usan el valor de la primera, y sin historial todo funciona como siempre. Así subir el objetivo no rompe una racha pasada, ni una «semana entera», ni la calibración de los retos. Un cambio automático rige desde el lunes de esa semana; uno manual, desde hoy.
- Lo usan la racha y los protectores (`goal_status`), los logros de racha y de semana completa, la carta semanal y la calibración de los retos (la «hora de alcance» y la proporción de días cumplidos de los últimos 14 días usan el objetivo de cada día). Código: `GoalPlan` y `next_auto_goal` en `crates/tapomo-core/src/goal.rs`.
- **Interfaz**: en Ajustes, «Automático (recomendado)» va primero y el texto de ayuda explica la regla (sin la frase de las lecciones si no cuentan). En automático, la semana en que el objetivo cambia, la tarjeta de Hoy dice «Esta semana tu objetivo sube/baja a {m} min»; el resto del tiempo no añade nada.

## Retos del día

- Hay **3 cada día**, elegidos de un repertorio y **calibrados con tu propia media de los últimos 14 días**, nunca con cifras absolutas. Así son alcanzables tanto si escribes a 25 ppm como a 90.
- Se ven en la pestaña Hoy como tarjetitas. Al completarlos se marcan con un sello de Tapomo. Los que no se hacen no aparecen como fallados.
- Repertorio inicial:
  - Haz 3 ráfagas de más de 1 minuto.
  - Supera tu ritmo medio en una ráfaga.
  - Escribe 300 caracteres seguidos sin borrar (ajustado a tu media).
  - Cumple tu objetivo diario antes de una hora límite personal (solo si sueles cumplirlo; ver abajo).
  - Escribe en 3 programas distintos.
  - Usa 10 atajos (con atajos activados).
  - Usa hoy el atajo que aprendiste ayer (fase B).
  - Haz una lección (0.4).
- **Prohibido** cualquier reto que empuje a escribir más tiempo del sano, como «escribe 2 horas». El volumen ya lo premia el objetivo diario.
- Mientras el usuario tenga menos de 3 días de historial, los retos son de bienvenida y muy fáciles.
- **Calibración implementada (0.3.2):**
  - Ráfagas largas (más de 1 minuto): tantas como tu media diaria, entre 1 y 3.
  - Superar tu ritmo medio: en una ráfaga de al menos 20 s, por encima de tu media ponderada de 14 días.
  - Sin borrar: el 80 % de tu mediana diaria de racha sin borrar, redondeado a 50, entre 100 y 1.500.
  - Objetivo antes de la hora límite: solo si cumpliste el objetivo al menos la mitad de tus días activos **y** en al menos 3 días de los últimos 14 se puede saber a qué hora lo alcanzaste.
    - **Hora de alcance** de un día: se ordenan sus ráfagas por hora de inicio y se acumula su duración; es el inicio de la ráfaga que cruza el objetivo más la parte de ella que hizo falta (en minutos).
    - **Hora límite personal** = la hora (redondeada hacia abajo: 18:40 → 18:00) de la mediana de esas horas de alcance, entre 12:00 y 22:00.
    - **Hora límite del día** (más justa, desde 2026-11-06: no todos los trabajos son de escribir a primera hora) = la personal, pero nunca antes de 3 h después de la primera tecla del día (redondeado hacia arriba a la hora: primera tecla 09:30 → 13:00), y como mucho 22:00. Antes de la primera tecla se muestra la personal; la primera ráfaga puede retrasarla.
    - **Progreso** = minutos escritos hoy en ráfagas que empiezan antes de la hora límite; se completa al llegar al objetivo (en minutos). Se muestra «{m} de {objetivo} min». Como el cálculo solo mira esas ráfagas, una vez pasada la hora no se puede completar ni cobrar.
    - Pasada la hora sin completarlo, la tarjeta lo muestra apagado con «Se acabó el tiempo» en lugar de los XP (y, como siempre, no se avisa de nada más). Queda «Dame más tiempo» (abajo).
  - 3 programas distintos: solo si sueles escribir en 1,5 o más programas al día.
  - Bienvenida: 3 ráfagas, 1.000 caracteres y 100 sin borrar.
  - La elección depende solo de los días anteriores, así que no cambia durante el día.
  - **Sin repetir:** un reto que salió ayer no sale hoy mientras el repertorio tenga otros suficientes (el trío de bienvenida queda fuera de la regla). Los retos de ayer se leen de lo que la app guardó (`ch_shown_<día>` en `settings`); si no hay nada guardado, se recalculan con la misma función pura repitiendo la elección desde 7 días atrás.
- **Botones de una vez al día** (2026-11-06), en el reto desplegado y solo si no está hecho; los dos son independientes:
  - **«Dame otro reto»**: cambia UNO de los tres retos (también un `early_goal` caducado) por el siguiente del mismo repertorio barajado del día (mismas reglas de elegibilidad, los de ayer al final), así que el sustituto es fijo para ese día. Una vez usado desaparece de los tres. Su progreso se calcula igual que el de un reto elegido normalmente y da los mismos XP. Sin repertorio de sobra (bienvenida, o solo 3 posibles) no aparece. `ch_shown_<día>` pasa a guardar la lista final, para que mañana se evite lo que de verdad salió.
  - **«Dame más tiempo»** (solo `early_goal`, también caducado): mueve la hora límite a las 18:00, o a las 20:00 si se pide pasadas las 16:00. Nunca la adelanta (si ya era más tarde, no aparece). El progreso sigue la misma regla con la nueva hora, y el texto y las notificaciones dicen la nueva hora.
  - Se guardan por día local en la tabla `challenge_days` (migración 11: `day`, `swapped_out`, `swapped_in`, `deadline_min`), así que sobreviven a reinicios. Nada sale del PC.
- **Pulsar un reto** lo despliega con una explicación corta con tus cifras reales (uno abierto a la vez; cada fila es un botón, con `aria-expanded`). Algunos añaden un botón: objetivo diario → Ajustes y el campo «Objetivo diario» (con un resalte breve), lección → Lecciones, atajos → sección de atajos.

## Niveles de las lecciones (1.2.0)

Cada lección del camino (fila central, superior, inferior, mayúsculas, números, puntuación, acentos, palabras frecuentes y frases) tiene tres niveles: **Inicial (bronce)**, **Intermedio (plata)** y **Difícil (oro)**. La biblioteca de textos, los pangramas, el sprint, el entrenador de dedos y la práctica del día siguen con una sola nota de estrellas.

- **Medalla:** se gana al terminar el nivel (1 ★ o más). Las estrellas de cada nivel siguen las reglas de siempre (2 ★ con un 95 % de precisión; 3 ★ con un 98 % y el objetivo). Medallas y estrellas no se pierden nunca.
- **Qué abre qué:** Intermedio se abre con 3 ★ en Inicial; Difícil, con 3 ★ en Intermedio. La lección siguiente se abre con **bronce y 2 ★** (antes bastaba con hacerla una vez). Una lección hecha, y todas las anteriores, siguen abiertas. Y una lección hecha antes de la 1.2.0 (un resultado de Inicial anterior a la migración, `lesson_tiers_since` en `settings`) sigue abriendo la siguiente con la regla antigua, aunque tenga 1 ★, así que el progreso de antes no bloquea nunca a nadie. Las instalaciones nuevas solo usan la regla nueva.
- **Objetivo:** 70 % / 85 % / 90 % del ritmo de siempre (la media de 30 días; si aún no se conoce, la base de la unidad), con un tope por lección: la base de la unidad en Inicial, base × 1,3 en Intermedio y base × 1,6 en Difícil (× 0,8 en las tres primeras lecciones graduales). Nunca menos de 5 ppm. La lección se puntúa con el objetivo que mostró al empezar (la app comprueba que esté entre 5 ppm y el tope del nivel). **Se congela** con la primera vuelta de ese nivel (tabla `lesson_targets`), así que ir más rápido después no mueve la meta; mientras no se conoce el ritmo de siempre no se congela nada y el objetivo sigue a la base.
- **Texto:** Inicial es el de siempre. Intermedio es 1,5 veces más largo y, si las letras conocidas forman bastantes palabras reales, las mezcla con el ejercicio. Difícil, igual de largo, añade mayúsculas y puntuación solo si ya se enseñaron en unidades anteriores, y empieza con el teclado y las manos ocultos (botón «Mostrar teclado», que se recuerda hasta cerrar la app).
- **Al actualizar (migración 13):** los resultados de antes cuentan como Inicial (`lesson_results.tier` = 0), así que quien tenía 3 ★ ya tiene Intermedio abierto. No se vuelve a pagar nada: la medalla de bronce y las 3 ★ de Inicial solo dan XP si no estaban ya en el historial, y la clave de la 0.4 (`lesson:<teclado>:<id>`) cuenta como un bronce ya pagado. Las claves nuevas son `lesson:<teclado>:<id>:t<nivel>` (medalla) y `…:t<nivel>:3` (3 ★).
- **Retos:** «Haz una lección» cuenta cualquier nivel.

## Logros (insignias)

Se amplía la lista de la 0.3.3 con niveles de rareza:

| Logro | Rareza |
|---|---|
| Primera ráfaga | Bronce |
| 100 ráfagas | Bronce |
| 1.000 ráfagas | Plata |
| 10.000 ráfagas | Oro |
| 1.000 caracteres sin borrar | Plata |
| 5.000 sin borrar | Oro |
| 10.000 caracteres en un día | Plata |
| Primer récord batido | Bronce |
| ¡Superándote! (zona dorada, 95–108 % de tu ritmo) 5 veces | Plata |
| 7 días seguidos | Bronce |
| 30 días seguidos | Plata |
| 100 días seguidos | Oro |
| Madrugador (antes de las 8) | Bronce |
| Búho (después de las 23) | Bronce |
| Una semana entera con el objetivo cumplido | Plata |
| Primer pleno de retos | Bronce |
| 30 plenos | Plata |
| Coronado (cara de corona) | Plata |
| Ni tocas el ratón (100 atajos en un día) | Plata |
| Maestro de atajos (1.000 atajos) | Oro |
| Primer atajo dominado (fase B) | Bronce |
| 10 atajos dominados | Oro |
| Primer bronce (primera medalla de una lección) | Bronce |
| 10 platas | Plata |
| 25 oros | Oro |
| Maestro de la fila central / superior / inferior (oro en todas sus lecciones, con un mismo teclado) | Plata |
| Todo en oro (oro en todas las lecciones del camino, con un mismo teclado) | Oro |

## Niveles

> Aprobado por Pol el 14-10-2026: curva y premios.

XP **acumulada** para llegar al nivel *n*: `47 × (n − 1)^1.8`.

- **Ritmo:**
  - Al principio se sube rápido: el primer día, 2 niveles.
  - Después se espacia.
  - Un usuario normal llega al nivel 50 en un año.
  - No hay tope: se puede seguir subiendo después del 50.
- **Premios:**
  - Hay un premio en los niveles 2, 3, 4, 5, 7, 10, 13, 16, 18, 19 y 20, y luego en cada nivel del 21 al 50; el último es el skin dorado del 50.
  - En la primera semana, un usuario normal recibe como mucho un premio, y uno intenso, dos.

Desde la 1.1.0 los primeros niveles dan premios a los peques (tirita, pecas, gorro con hélice; más tirita de estrellas y gorro menta). Quien ya había pasado esos niveles los recibe solo y lo ve en la tarjeta «Novedades de la 1.1.0» (`ui/whatsnew.js`, una sola vez tras actualizar; ahí aparece «Ya son tuyos: …» con sus miniaturas y un enlace «Probar el gorro»). Que ya se haya contado se guarda en `tapomo.seen_new_rewards_1_1` (`localStorage`).

Cada nivel con premio desbloquea **un solo premio** (antes eran packs de dos o tres cada 3 niveles): tierno, cañero, de broma, de fuerza o un disfraz. Se elige estilo, no se etiqueta para chicos o chicas.

**Quien ya tenía premios no pierde ninguno:** la primera vez que arranca la versión nueva, la app guarda (`tapomo.legacy_unlocked`, en `localStorage`) la lista de lo que la tabla antigua ya le había desbloqueado a su nivel. Esa lista se suma a la tabla nueva y esos premios no se vuelven a anunciar al subir de nivel. Si el nivel 4 no se había alcanzado, la lista queda vacía. La tabla antigua sigue en `ui/wardrobe.js` como `LEGACY_PACKS`.

| Nivel | XP | Premio |
|---|---|---|
| 2 | 47 | Tirita |
| 3 | 164 | Pecas |
| 4 | 340 | Gafas de sol de chulito |
| 5 | 570 | Gorro con hélice |
| 7 | 1.182 | Lacito |
| 10 | 2.453 | Skin fresa |
| 13 | 4.117 | Bigote postizo |
| 16 | 6.153 | Flequillo |
| 18 | 7.707 | Tirita de estrellas |
| 19 | 8.543 | Bufanda |
| 20 | 9.416 | Gorro con hélice menta |
| 21 | 10.326 | Gorra al revés |
| 22 | 11.274 | Cejas pobladas |
| 23 | 12.259 | Gafas redondas |
| 24 | 13.280 | Skin matcha |
| 25 | 14.338 | Auriculares gamer |
| 26 | 15.431 | Tupé |
| 27 | 16.560 | Parche pirata |
| 28 | 17.724 | Auriculares |
| 29 | 18.923 | Barba de leñador |
| 30 | 20.156 | Gorrito de lana |
| 31 | 21.425 | Cinta ninja |
| 32 | 22.727 | Skin mango |
| 33 | 24.064 | Melenita |
| 34 | 25.434 | Pajarita |
| 35 | 26.839 | Pesa |
| 36 | 28.276 | Capa |
| 37 | 29.747 | Barba hipster |
| 38 | 31.251 | Disfraz de superhéroe |
| 39 | 32.788 | Skin arándano |
| 40 | 34.357 | Casco vikingo |
| 41 | 35.959 | Gorro de chef |
| 42 | 37.593 | Musculitos |
| 43 | 39.260 | Corona de flores |
| 44 | 40.958 | Cicatriz en X |
| 45 | 42.689 | Disfraz de dinosaurio |
| 46 | 44.451 | Skin sésamo negro |
| 47 | 46.245 | Aureola de estrellitas |
| 48 | 48.070 | Disfraz de astronauta |
| 49 | 49.927 | Traje de rockero |
| 50 | 51.814 | Skin Tapomo dorado |

- **Reglas del personaje:**
  - Los accesorios se añaden encima de Tapomo.
  - Las skins solo cambian el color del mochi, nunca la forma.
- **Armario:** en la ventana principal se eligen la skin y los accesorios. Los dibujos y las reglas están en `ui/wardrobe.js` (vienen del laboratorio, `lab/`).
- **Reglas de ropa:** cada prenda ocupa una o varias zonas (cabeza, frente, orejas, ojos, cejas, bigote, barba, marca, cuello, espalda, brazos, torso, aura, cuerpo completo) y puede excluir otras. Al ponerse una, Tapomo se quita lo que choca y lo dice («Quitado: …»). Los disfraces de cuerpo entero quitan todo lo externo y solo dejan lo de la cara y la aureola.
- **Estilo llamativo o sutil:** lo elige el usuario (por defecto, llamativo). Solo cambian lacito, bufanda, gorrito, capa, corona de flores, auriculares gamer, musculitos, fresa y dorado; el resto es igual en los dos.
- **Niveles sin premio:** también tienen la celebración de Tapomo.
- **Próximo premio:** siempre se ve, con su barra de progreso («Gafas redondas en el nivel 7»).

### Simulación (días naturales hasta cada nivel)

Es un modelo con medias y sin azar:

| Perfil | Uso | XP por día activo | Nv 4 | Nv 7 | Nv 10 | Nv 20 | Nv 30 | Nv 40 | Nv 50 |
|---|---|---|---|---|---|---|---|---|---|
| Ligero | 3 días/sem., 4.000 car., objetivo 60 %, 1,5 retos | ~90 | 8 | 30 | 64 | 241 | 520 | 890 | 1.340 (3,7 años) |
| Normal | 5 días/sem., 15.000 car., objetivo 90 %, 2,3 retos | ~195 | 2 | 9 | 17 | 67 | 144 | 247 | 372 (1 año) |
| Intenso | 6 días/sem., 40.000 car., objetivo siempre, 2,8 retos | ~260 | 2 | 5 | 11 | 43 | 90 | 155 | 233 (8 meses) |

- **Uso de la app:** un usuario intenso solo va 1,6 veces más rápido que uno normal, aunque escribe casi 3 veces más.
- **Usuario ligero:**
  - Tarda más porque abre la app menos días, no porque escriba despacio.
  - Aun así, recibe su primer premio en la primera semana y el nivel 10 a los 2 meses.

## Atajos: niveles por días de uso (fase B)

Cada atajo del catálogo tiene su propio nivel, según los **días distintos** en que lo has usado (no el número de veces):

| Días usados | Nivel | XP al llegar |
|---|---|---|
| 0 | Por descubrir (silueta en el álbum) | — |
| 1–3 | Aprendiendo | +5 |
| 4–7 | Cogiendo el tranquillo | +10 |
| 8–10 | Casi lo tienes | +15 |
| 11 o más | Dominado | +25 |

- **Por qué días y no veces:** mide hábito, y además es imposible de farmear, porque 500 `Ctrl+C` en un día cuentan como un día.
- **Datos guardados por atajo:** solo `days_used` y `last_day`, sin historial por día. Un día cuenta si se usó al menos una vez.
- **Excepciones por idioma:** el uso de cualquier variante cuenta para el mismo atajo (en Word en español, `Ctrl+G` y `Ctrl+S` cuentan los dos para «Guardar»).
- **«Ya lo sé»:** marca el atajo como conocido para que deje de sugerirlo, pero **no da nivel**. El nivel solo llega usándolo.
- **Nunca baja.** Si dejas de usar un atajo durante meses, conserva su nivel.
- **Celebraciones sin ruido:**
  - Con Tapomo y globo, solo al llegar a «Dominado» y la primera vez que usas un atajo que te sugirió («¡Ya usas `Ctrl+Mayús+T`!»).
  - Los demás cambios de nivel se ven en el álbum con un puntito de novedad.
  - Si en un mismo día suben muchos, se agrupan en un único globo («¡6 atajos nuevos en tu álbum!»).
- **Atajos cotidianos:** `Ctrl+C` y `Ctrl+V` llegarán a «Dominado» en dos semanas en casi todo el mundo. Es bueno, porque da victorias tempranas. El aprendizaje de verdad está en los atajos menos habituales.
- **XP máxima del catálogo v1:** 30 atajos × 55 = 1.650 XP en total, una sola vez.

## XP retroactiva (usuarios con historial)

- Se calcula a partir de las ráfagas guardadas: escribir (con el mismo tope diario), objetivo diario cumplido y días seguidos.
- No se calculan retos, récords ni atajos, porque no existían.
- Se da de golpe con una única celebración: «Tapomo ha repasado tu historial: ¡empiezas en el nivel 6!».

## Decisiones de Pol (14-10-2026)

1. **Nombres:**
   - «Retos del día».
   - Niveles de atajo: «Aprendiendo», «Cogiendo el tranquillo», «Casi lo tienes» y «Dominado».
2. **Reparto:** se queda en un 55 % escribir y un 45 % hábitos.
3. **Ritmo de los niveles:** el usuario normal llega al nivel 50 en un año. Ver «Niveles».
4. **Premios:** uno casi cada nivel, con accesorios y skins.
