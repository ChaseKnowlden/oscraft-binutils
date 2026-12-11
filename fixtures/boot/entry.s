.intel_syntax noprefix
.section .text.entry,"ax",@progbits
.globl boot_entry
.type boot_entry, @function
boot_entry:
    call boot_checkpoint
.Lhalt:
    hlt
    jmp .Lhalt
.size boot_entry, . - boot_entry
.section .note.GNU-stack,"",@progbits
