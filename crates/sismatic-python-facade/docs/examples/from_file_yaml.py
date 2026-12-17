from sismatic.direct import Sis
import time
import logging
logging.basicConfig(level=logging.INFO)

sis = Sis.from_file("./inventory.yaml")
while True:
    print(sis.ids())
    time.sleep(5)
