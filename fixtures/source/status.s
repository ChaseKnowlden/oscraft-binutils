.intel_syntax noprefix

.section .text
.globl exit_status
.type exit_status, @function
exit_status:
    xor eax, eax
    ret
.size exit_status, . - exit_status

.section .rodata
.type fixture_readonly, @object
fixture_readonly:
    .byte 0x42
.size fixture_readonly, . - fixture_readonly

.data
.globl fixture_data
.type fixture_data, @object
fixture_data:
    .long 0x12345678
.size fixture_data, . - fixture_data

.bss
.globl fixture_bss
.type fixture_bss, @object
fixture_bss:
    .skip 8
.size fixture_bss, . - fixture_bss

.section .note.GNU-stack,"",@progbits
