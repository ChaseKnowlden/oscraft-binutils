.intel_syntax noprefix
.text
.globl boot_checkpoint
.type boot_checkpoint, @function
boot_checkpoint:
    cld
    lea rsi, [rip + checkpoint]
    mov edx, 0xe9
    xor eax, eax
.Lnext:
    .byte 0xac # lodsb
    test eax, eax
    jz .Lexit
    .byte 0xee # out dx, al
    jmp .Lnext
.Lexit:
    mov edx, 0xf4
    mov eax, 16
    .byte 0xef # out dx, eax
    ret
.size boot_checkpoint, . - boot_checkpoint

.section .rodata
checkpoint:
    .byte 79, 83, 67, 82, 65, 70, 84, 95, 66, 73, 78, 85, 84, 73, 76, 83, 95, 66, 79, 79, 84, 10, 0
.section .note.GNU-stack,"",@progbits
