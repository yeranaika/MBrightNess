# Matriz de trazabilidad RF/RNF → pruebas de aceptación (T9)

Pruebas en `crates/brillo-core/tests/`: `rf_monitores.rs`, `rf_reglas.rs`,
`rf_cli_ipc.rs`, `rf_log.rs` (activas) y `pendientes.rs` (todas `#[ignore]`,
fallan con `todo!`/aserción al quitar el ignore hasta que la tarea indicada
las complete). Helpers comunes en `tests/common/mod.rs`. Solo usan contratos,
`MockBackend` y `FakeClock`.

Estado: **activa** = corre en `cargo test --workspace`; **ignore → Tn** = espera
a esa tarea (hardware o UI real).

## Requerimientos funcionales

| RF | Prueba(s) | Archivo | Estado |
|----|-----------|---------|--------|
| RF-01 | `rf_01_list_muestra_numero_alias_nombre_id_y_ddc`, `rf_01_un_monitor_sin_alias_se_lista_con_alias_nulo` | rf_monitores | activa |
| RF-02 | `rf_02_el_id_es_fabricante_producto_y_conector`, `rf_02_el_alias_sigue_al_monitor_aunque_cambie_el_orden_de_enumeracion` | rf_monitores | activa |
| RF-02 (EDID real, reinicio/cambio de principal) | `rf_02_el_id_se_arma_con_edid_y_no_cambia_al_reiniciar_ni_al_cambiar_el_principal` | pendientes | ignore → T4 |
| RF-03 | `rf_03_fija_0_50_y_100_en_cada_monitor_por_separado`, `rf_03_el_porcentaje_se_acota_a_0_100` | rf_monitores | activa |
| RF-03 (conversión al rango mín/máx real) | `rf_03_el_porcentaje_se_convierte_al_rango_min_max_que_reporta_el_monitor` | pendientes | ignore → T4 |
| RF-04 | `rf_04_caso_09_set_falla_2_veces_y_acierta_a_la_tercera_con_vcp_0x10` | pendientes | ignore → T4 |
| RF-04 (3 fallos → log + otro monitor sigue) | `rf_04_caso_09_si_fallan_los_3_intentos_se_registra_en_el_log_y_el_otro_monitor_se_aplica` | pendientes | ignore → T10 |
| RF-05 | `rf_05_monitor_sin_ddc_figura_deshabilitado_y_el_otro_sigue`, `rf_05_el_motor_no_manda_nada_al_monitor_sin_ddc` | rf_monitores | activa |
| RF-06 | `rf_06_clic_izquierdo_abre_el_panel_con_un_slider_por_monitor_y_se_cierra_con_esc` | pendientes | ignore → T7 |
| RF-07 | `rf_07_caso_12_arrastre_de_200_eventos_en_2_s_escribe_a_lo_sumo_20_veces_y_deja_el_ultimo` | pendientes | ignore → T10 |
| RF-08 | `rf_08_clic_derecho_abre_el_menu_con_los_7_items` | pendientes | ignore → T7 |
| RF-09 | `rf_09_el_ejemplo_de_la_spec_parsea_con_todas_las_formas_de_disparador`, `rf_09_disparador_hora`, `rf_09_disparador_atardecer_con_desfase_calcula_el_sol_de_santiago`, `rf_09_la_regla_de_sol_dispara_en_el_motor`, `rf_09_disparadores_de_evento_inicio_desbloqueo_reanudar_y_cambio_de_monitores`, `rf_09_disparador_app_en_primer_plano_y_vuelta_al_salir`, `rf_09_disparador_atajo_de_teclado`, `rf_09_caso_01…06` (6 casos de borde: medianoche, fin de semana, DST ±, reanudar 8 h, app+override) | rf_reglas | activa |
| RF-10 | `rf_10_las_reglas_apuntan_a_todos_a_un_numero_o_a_un_alias`, `rf_10_el_alias_se_resuelve_por_id_estable`, `rf_10_alias_desconocido_es_error_con_numero_de_linea` | rf_reglas | activa |
| RF-11 | `rf_11_acepta_absoluto_y_relativo_y_rechaza_lo_invalido`, `rf_11_el_resultado_relativo_se_acota_a_0_100`, `rf_11_caso_08_relativo_menos_20_sobre_brillo_10_queda_en_0` | rf_reglas | activa |
| RF-12 | `rf_12_fade_0_a_100_en_1s_hace_a_lo_sumo_11_escrituras_y_termina_en_100`, `rf_12_un_fade_nuevo_sobre_el_mismo_monitor_cancela_al_anterior`, `rf_12_caso_11_fade_de_10_min_de_80_a_40_hace_a_lo_sumo_41_escrituras` | rf_reglas | activa |
| RF-13 (lógica de recarga/errores) | `rf_13_caso_10_config_con_3_errores_los_reporta_los_3_con_su_linea`, `rf_13_con_error_en_el_archivo_se_mantiene_la_config_anterior`, `rf_13_un_archivo_valido_reemplaza_a_la_config_anterior` | rf_reglas | activa |
| RF-13 (vigilancia de archivo, 500 ms) | `rf_13_guardar_el_archivo_3_veces_seguidas_produce_una_sola_recarga_tras_500_ms` | pendientes | ignore → T5 |
| RF-14 | `rf_14_hasta_siguiente_regla_suspende_la_automatizacion_hasta_la_proxima`, `rf_14_caso_07_minutos_60_a_los_59_no_aplica_y_a_los_61_si`, `rf_14_nunca_lo_manual_no_suspende_la_automatizacion`, `rf_14_en_pausa_no_se_aplica_lo_horario_pero_si_lo_manual` | rf_reglas | activa |
| RF-15 (lógica de paso/acotado) | `rf_15_por_defecto_ctrl_alt_arriba_y_abajo_suben_y_bajan_10_en_todos`, `rf_15_el_paso_es_configurable_y_acota_en_0_100` | rf_reglas | activa |
| RF-15 (atajo ya tomado) | `rf_15_un_atajo_ya_tomado_avisa_y_la_app_sigue` | pendientes | ignore → T5 |
| RF-16 (orden al ejecutor, timeout 30 s) | `rf_16_la_regla_con_ejecutar_manda_el_programa_con_timeout_de_30_s` | rf_reglas | activa |
| RF-16 (.bat real sin ventana) | `rf_16_ejecutar_corre_un_bat_sin_ventana_con_timeout_de_30_s_y_salida_al_log` | pendientes | ignore → T5 |
| RF-17 | `rf_17_cada_orden_va_y_vuelve_por_el_protocolo_json_con_version`, `rf_17_la_app_atiende_las_9_ordenes`, `rf_17_list_get_y_status_devuelven_datos_para_los_scripts`, `rf_17_set_acepta_destino_igual_valor_absoluto_y_relativo` | rf_cli_ipc | activa |
| RF-18 | `rf_18_con_la_app_corriendo_la_peticion_pasa_por_el_motor`, `rf_18_sin_la_app_la_cli_actua_directo_sobre_los_monitores`, `rf_18_ambas_rutas_dan_la_misma_lista_de_monitores`, `rf_18_el_protocolo_funciona_sobre_un_flujo_real_cliente_servidor` | rf_cli_ipc | activa |
| RF-19 | `rf_19_los_codigos_de_salida_son_0_1_2_3_4_5`, `rf_19_codigo_0_ok`, `rf_19_codigo_1_uso_incorrecto`, `rf_19_codigo_2_monitor_no_encontrado`, `rf_19_codigo_3_fallo_ddc`, `rf_19_codigo_4_error_de_config`, `rf_19_codigo_5_app_no_responde` | rf_cli_ipc | activa |
| RF-20 | `rf_20_iniciar_con_windows_escribe_la_clave_run_de_hkcu_sin_administrador` | pendientes | ignore → T5 |
| RF-21 | `rf_21_una_sola_instancia_y_el_segundo_exe_muestra_el_panel_de_la_primera` | pendientes | ignore → T5 |
| RF-22 (rotación y formato) | `rf_22_los_limites_por_defecto_son_1_mb_por_archivo_y_3_archivos`, `rf_22_el_log_rota_sin_pasar_del_limite_ni_de_3_archivos`, `rf_22_cada_linea_lleva_marca_de_tiempo_y_nivel` | rf_log | activa |
| RF-22 (qué se registra: reglas, DDC, sistema) | `rf_22_el_log_registra_reglas_aplicadas_errores_ddc_y_eventos_del_sistema` | pendientes | ignore → T10 |
| RF-23 | `rf_23_los_perfiles_con_nombre_aplican_su_conjunto_de_acciones` | rf_reglas | activa |

## Requerimientos no funcionales

| RNF | Prueba(s) | Archivo | Estado |
|-----|-----------|---------|--------|
| RNF-01 (≤ 3 MB) | `rnf_01_el_ejecutable_release_pesa_3_mb_o_menos` | pendientes | ignore → T11 |
| RNF-02 (RAM ≤ 15 MB) | `rnf_02_ram_en_reposo_15_mb_o_menos_de_working_set` | pendientes | ignore → T11 |
| RNF-03 (CPU < 0,1 %) | `rnf_03_cpu_en_reposo_menos_de_0_1_por_ciento_en_10_min` | pendientes | ignore → T11 |
| RNF-04 (sin sondeo) | `rnf_04_el_motor_ocioso_no_programa_ningun_despertar`, `rnf_04_el_motor_duerme_hasta_el_proximo_disparador_horario`, `rnf_04_el_hilo_del_motor_bloquea_sin_sondeo_y_termina_con_quit` | rf_reglas | activa |
| RNF-05 (icono < 300 ms) | `rnf_05_el_icono_aparece_en_menos_de_300_ms` | pendientes | ignore → T11 |
| RNF-06 (panel < 150 ms) | `rnf_06_el_panel_abre_en_menos_de_150_ms_desde_el_clic` | pendientes | ignore → T7 |
| RNF-07 (sin dependencias, VM limpia) | `rnf_07_corre_en_una_vm_limpia_de_windows_10_sin_runtime_ni_instalador` | pendientes | ignore → T11 |
| RNF-08 (sin administrador) | `rnf_08_todo_funciona_como_usuario_normal_sin_elevar` | pendientes | ignore → T11 |
| RNF-09 (robustez) | `rnf_09_un_monitor_que_falla_no_detiene_a_los_otros`, `rnf_09_el_workspace_prohibe_unwrap_y_expect_fuera_de_pruebas` | rf_monitores | activa |
| RNF-10 (handles) | `rnf_10_el_handlecount_no_sube_tras_1000_cambios_de_brillo` | pendientes | ignore → T11 |
| RNF-11 (DPI) | `rnf_11_el_panel_se_ve_nitido_a_100_125_y_150_por_ciento_de_escala` | pendientes | ignore → T7 |
| RNF-12 (tema) | `rnf_12_el_panel_sigue_el_modo_claro_u_oscuro_de_windows` | pendientes | ignore → T7 |
| RNF-13 (calidad/CI) | `rnf_13_la_ci_ejecuta_fmt_clippy_y_test` | pendientes | ignore → T8 |
| RNF-14 (portabilidad) | `rnf_14_la_config_va_en_appdata_o_junto_al_exe_en_modo_portable` | pendientes | ignore → T10 |

## Conteo (debe cuadrar con `cargo test --workspace`)

| Archivo | Activas | Ignoradas |
|---------|--------:|----------:|
| `tests/rf_monitores.rs` | 10 | 0 |
| `tests/rf_reglas.rs` | 36 | 0 |
| `tests/rf_cli_ipc.rs` | 15 | 0 |
| `tests/rf_log.rs` | 3 | 0 |
| `tests/pendientes.rs` | 0 | 25 |
| **Total T9** | **64** | **25** |

Ignoradas por tarea: T4 → 3, T5 → 5, T7 → 5, T8 → 1, T10 → 4, T11 → 7 (suma 25).
(Las pruebas unitarias propias de `src/` no se cuentan aquí.)

## RF/RNF sin prueba activa y motivo

Todos los RF y RNF tienen al menos una prueba. Sin cobertura activa (solo
ignorada, por requerir hardware/UI/Windows real): RF-04, RF-06, RF-07, RF-08,
RF-20, RF-21, RNF-01, 02, 03, 05, 06, 07, 08, 10, 11, 12, 13, 14. Con cobertura
parcial activa + parte ignorada: RF-02, RF-03, RF-13, RF-15, RF-16, RF-22.
