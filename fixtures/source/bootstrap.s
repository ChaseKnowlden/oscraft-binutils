.intel_syntax noprefix

.section .text
.globl bootstrap
.type bootstrap, @function
bootstrap:
    cli
    cld
    lea rsp, [rip + bootstrap_stack_top]
    xor ebp, ebp
    push r12
    mov r12, rdi
    sub rsp, 16
    mov qword ptr [rsp + 8], r12
    mov rdi, qword ptr [rsp + 8]
    call .Lready
    call kernel_main
    add rsp, 16
    pop r12
    ret
.Lready:
    mov r8d, 17
    movabs r10, 0x123456789abcdef0
    mov r9, qword ptr [r13 - 256]
    ret
.size bootstrap, . - bootstrap

.section .bss
.p2align 4
bootstrap_stack:
    .skip 512
.globl bootstrap_stack_top
bootstrap_stack_top:

.section .rodata
.p2align 3, 0
.quad bootstrap + 8

.section .note.GNU-stack,"",@progbits
