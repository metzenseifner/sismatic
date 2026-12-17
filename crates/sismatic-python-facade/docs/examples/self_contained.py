from sismatic.direct import Sis
import logging
logging.basicConfig(level=logging.INFO)

inventory = {
    "sismatic": {
        "schema_version": 2,
        "defaults": {
            "username": "joe",
            "password": "schmoe",
            "eager": True,
            "sis_keepalive_secs": 120,
            "eager_retry_secs": 30,
            "port": 22023,
        },
        "devices": [
            {"id": "Hall A", "host": "https://10.0.150.1"},
            {"id": "Hall B", "host": "https://10.0.150.2"},
        ],
    },
}
sis = Sis.from_config(inventory)
print(sis.ids())
