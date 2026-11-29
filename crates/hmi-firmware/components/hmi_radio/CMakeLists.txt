idf_component_register(
    SRCS "hmi_radio.c"
    INCLUDE_DIRS "."
    REQUIRES esp_wifi esp_adc freertos hmi_board
)
