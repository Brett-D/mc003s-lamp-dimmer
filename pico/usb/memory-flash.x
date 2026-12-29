_unified_flash = 0x10000000;
SECTIONS {
  .boot2 0x10000000 : {
    KEEP(*(.boot2));
  } > FLASH
} INSERT BEFORE .vector_table;
