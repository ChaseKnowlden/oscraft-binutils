.intel_syntax noprefix

.section .text
.globl exit_status
.type exit_status, @function
exit_status:
    xor eax, eax
    ret
.size exit_status, . - exit_status

.section .note.GNU-stack,"",@progbits
