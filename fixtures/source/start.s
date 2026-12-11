.intel_syntax noprefix

.section .text
.globl _start
.type _start, @function
_start:
    call exit_status
    mov edi, eax
    mov eax, 60
    syscall
.size _start, . - _start

.section .note.GNU-stack,"",@progbits
