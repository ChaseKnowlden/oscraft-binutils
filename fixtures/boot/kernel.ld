ENTRY(boot_entry)
SECTIONS
{
    . = 0x100000;
    .text : { KEEP(*(.text.entry)) *(.text .text.*) }
    .rodata ALIGN(16) : { *(.rodata .rodata.*) }
    /DISCARD/ : { *(.note.GNU-stack) }
}
